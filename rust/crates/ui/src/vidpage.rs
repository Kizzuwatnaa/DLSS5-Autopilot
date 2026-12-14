//! The port of core/ui/vidpage.py: DLSS 5 on a file, a link, a webcam or a
//! screen, and on any window through the mirror (core/mirror.py,
//! experimental). Drawn from Ctl's video controller (ctl/src/video.rs); the
//! busy button's percent (UiCmd::VideoProgress) is read live every frame.

use std::time::{Duration, Instant};

use dlss5_core::py::json::J;
use dlss5_ctl::video::MIRROR_HOTKEY;
use dlss5_ctl::{ji, pstr, G};
use eframe::egui::{Key, Modifiers};

use dlss5_i18n::{t, t_or};
use crate::kit::{Btn, BtnKind, Drop, Fld, Kit, Link, Tog};
use crate::rt::{self, Frame, Rt};
use crate::shell::{Cmd, Page};
use crate::theme::{self as T, px};

use dlss5_video::{PLAYER, SCALES, STYLES};

/// video.SCALES / video.STYLES are compared and stored as they are; these
/// are only what is drawn for them.
fn scale_label(s: &str) -> String {
    match s {
        "native" => t!("video.scale_native"),
        "4K (3840 wide)" => t!("video.scale_4k"),
        _ => s.to_string(),
    }
}

fn busy_label(busy: &str) -> String {
    t_or(&format!("video.busy_{busy}"), busy, &[])
}

/// video.known() and its installed flag, read when the page's state moved
/// and at most every 2 s otherwise: it reads prefs and the player folder.
struct Known {
    key: String,
    at: Option<Instant>,
    g: Option<G>,
    installed: bool,
}

pub struct VideoPage {
    pub rt: Rt,
    frame: Frame,
    known: Known,
    /// the link box's text (None until the page first drew: then the
    /// controller's last link, as the Python did)
    url: Option<String>,
}

impl VideoPage {
    pub fn new(rt: Rt) -> VideoPage {
        VideoPage { rt, frame: Frame::default(), known: Known { key: String::new(), at: None, g: None, installed: false }, url: None }
    }
}

fn open_game(rt: &Rt, g: &G) {
    let g = g.clone();
    rt.ctl(move |_c, v, _b| {
        v.open_game(&g);
        Ok(())
    });
}

fn section(kit: &mut Kit, title: &str, x: f32, y: f32, w: f32) -> f32 {
    kit.text(x, y, title, T::DIM, 9.0, false, "w", None);
    kit.line(x + T::width(title, T::mono(9.0, false)) + px(12.0), y, x + w, y, T::LINE);
    y + px(26.0)
}

impl Page for VideoPage {
    fn name(&self) -> &str {
        "video"
    }
    fn rail(&self) -> usize {
        2
    }

    fn shown(&mut self) {
        self.known.at = None;
        self.rt.ctl(|c, v, b| {
            if c.player(b)?.is_some() && c.video.cameras.is_none() {
                c.list_sources(v, b)?;
            }
            if c.video.mirror_pid.is_none() && c.video.mirror_busy.is_empty() {
                c.mirror_look(v, b)?;
            }
            Ok(())
        });
    }

    fn key(&mut self, _key: Key, _mods: Modifiers) -> bool {
        false
    }

    fn draw(&mut self, kit: &mut Kit, _cmds: &mut Vec<Cmd>, width: f32) -> f32 {
        let rt = self.rt.clone();
        // VideoProgress: the percent and its line are read live below
        let _ = rt.inbox("video");
        let VideoPage { frame, known, url, .. } = self;
        frame.draw(&rt, kit, |kit, st| {
            let key = format!("{}|{}|{}|{}", rt.gen("video"), st.ctl.video.busy, st.game.busy, st.ctl.video.capturing);
            let stale = known.at.map(|t| t.elapsed() > Duration::from_secs(2)).unwrap_or(true);
            if known.key != key || stale {
                known.g = st.ctl.player(rt.backend()).unwrap_or(None);
                known.installed = known.g.as_ref().map(|g| g.installed()).unwrap_or(false);
                known.key = key;
                known.at = Some(Instant::now());
            }
            if url.is_none() {
                *url = Some(st.ctl.video.url.clone());
            }
            let u = url.as_mut().unwrap();
            draw_page(kit, st, &rt, known, u, width)
        })
    }
}

/// A button as wide as its words (glyph and padding included), never
/// narrower than the English layout's width.
fn bw(label: &str, floor: f64, bold: bool) -> f32 {
    px(floor).max(T::width(label, T::mono(11.0, bold)) + px(62.0))
}

fn draw_page(kit: &mut Kit, st: &mut rt::St, rt: &Rt, known: &Known, url: &mut String, width: f32) -> f32 {
    let pad = px(44.0);
    let w = (width - 2.0 * pad).min(px(1100.0));
    // the same header as the library and remix
    kit.text(pad, px(50.0), &t!("title.video"), T::TEXT, 22.0, true, "w", None);
    kit.text(pad + px(2.0), px(84.0), &t!("page.video_sub"), T::MUTED, 10.0, false, "w", None);
    let mut y = px(130.0);
    let busy = st.ctl.video.busy.clone();
    let is_busy = !busy.is_empty();
    if is_busy {
        let (p, m) = match &st.ctl.video.progress {
            J::List(l) if l.len() == 2 => (l[0].clone(), l[1].clone()),
            _ => (ji(0), J::s("")),
        };
        let pf = p.to_float().unwrap_or(0.0) as f32;
        kit.button(pad, y, px(420.0), &format!("{}  \u{b7}  {}%", busy_label(&busy), pstr(&p)), Btn {
            glyph: Some("refresh"),
            kind: BtnKind::Primary,
            progress: Some(pf.clamp(0.0, 100.0) / 100.0),
            key: Some("video-busy"),
            ..Default::default()
        });
        kit.text(pad, y + px(66.0), &T::fit(&pstr(&m), T::mono(9.0, false), w), T::DIM, 9.0, false, "w", None);
        y += px(100.0);
    }
    let Some(g) = known.g.clone() else {
        // what it can do, as four tiles, then the one thing to press
        let tiles = [
            ("file", "video.tile_file"),
            ("link", "video.tile_link"),
            ("camera", "video.tile_camera"),
            ("screen", "video.tile_screen"),
        ];
        let cols = if w >= px(1000.0) { 4 } else { 2 };
        let gap = px(14.0);
        let tw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
        let th = px(92.0);
        for (i, (glyph, key)) in tiles.iter().enumerate() {
            let tx = pad + (i % cols) as f32 * (tw + gap);
            let ty = y + (i / cols) as f32 * (th + gap);
            kit.rect(tx, ty, tx + tw, ty + th, Some(T::SURF), None);
            kit.glyph(tx + px(30.0), ty + th / 2.0, glyph, T::AMBER, 16.0, "center");
            let head = dlss5_i18n::t(key, &[]);
            let line = dlss5_i18n::t(&format!("{key}_sub"), &[]);
            kit.text(tx + px(60.0), ty + px(36.0), &T::fit(&head, T::mono(10.0, true), tw - px(72.0)), T::TEXT, 10.0, true, "w", None);
            kit.text(tx + px(60.0), ty + px(60.0), &T::fit(&line, T::mono(9.0, false), tw - px(72.0)), T::MUTED, 9.0, false, "w", None);
        }
        y += tiles.len().div_ceil(cols) as f32 * (th + gap) + px(18.0);
        if !is_busy {
            let tip = t!("video.setup_tip", player = PLAYER);
            let label = t!("btn.setup_player");
            let w0 = bw(&label, 280.0, true);
            let h = kit.button(pad, y, w0, &label, Btn {
                glyph: Some("download"),
                kind: BtnKind::Primary,
                tip: &tip,
                ..Default::default()
            });
            if h.clicked {
                rt.ctl(|c, v, b| c.video_setup(v, b));
            }
            let hint = t!("video.setup_hint", player = PLAYER);
            let hx = pad + w0 + px(20.0);
            // two short lines beside the button rather than a cut one: the cut half is the F6 key
            kit.text(hx, y + px(23.0), &hint, T::DIM, 9.0, false, "w", Some(pad + w - hx));
            y += px(80.0);
        }
        y = mirror_block(kit, st, rt, pad, y, w);
        return y + px(40.0);
    };
    // the player itself. A button that would run past the right edge goes
    // to the next row (Tk cut it at a high scale, #144's rule: whole buttons).
    let mut x = pad;
    let wrap = |x: &mut f32, y: &mut f32, bw: f32| {
        if *x > pad && *x + bw > pad + w {
            *x = pad;
            *y += px(58.0);
        }
    };
    if !is_busy {
        if known.installed {
            let label = t!("btn.open_player");
            let w1 = bw(&label, 250.0, true);
            if kit.button(x, y, w1, &label, Btn { glyph: Some("play"), kind: BtnKind::Primary, ..Default::default() }).clicked {
                rt.ctl(|c, v, b| c.video_open_player(v, b));
            }
            x += w1 + px(12.0);
            let label = t!("btn.nr_toggle");
            let w2 = bw(&label, 300.0, false);
            wrap(&mut x, &mut y, w2);
            if kit.button(x, y, w2, &label, Btn { glyph: Some("refresh"), ..Default::default() }).clicked {
                rt.ctl(|c, v, b| c.video_toggle(v, b));
            }
            x += w2 + px(12.0);
            let label = t!("btn.settings");
            let w3 = bw(&label, 180.0, false);
            wrap(&mut x, &mut y, w3);
            if kit.button(x, y, w3, &label, Btn { glyph: Some("gear"), ..Default::default() }).clicked {
                open_game(rt, &g);
            }
        } else {
            let tip = t!("video.install_tip");
            if kit
                .button(x, y, bw(&t!("btn.install"), 250.0, true), &t!("btn.install"), Btn {
                    glyph: Some("download"),
                    kind: BtnKind::Primary,
                    tip: &tip,
                    ..Default::default()
                })
                .clicked
            {
                open_game(rt, &g);
            }
        }
    }
    y += px(80.0);
    // a link
    y = section(kit, &t!("video.sec_link"), pad, y, w);
    // the box and its two buttons on one row, or the buttons under the box
    // when the box would be narrower than its placeholder's start
    let (play_l, dl_l) = (t!("btn.play"), t!("btn.download_play"));
    let (play_w, dl_w) = (bw(&play_l, 120.0, false), bw(&dl_l, 260.0, false));
    let beside = play_w + dl_w + px(40.0);
    let one_row = w - beside >= px(260.0);
    let fw = if one_row { w - beside } else { w };
    let fa = kit.field(pad, y, fw, &t!("video.url_hint"), url, Fld { glyph: Some("link"), ..Default::default() });
    let (bx, by) = if one_row { (pad + fw + px(12.0), y) } else { (pad, y + px(52.0)) };
    let play = kit.button(bx, by, play_w, &play_l, Btn { glyph: Some("play"), h: Some(px(40.0)), enabled: !is_busy, ..Default::default() });
    if fa.entered || play.clicked {
        let u = url.clone();
        rt.ctl(move |c, v, b| c.video_play_url(v, b, &u));
    }
    let dl = kit.button(bx + play_w + px(12.0), by, dl_w, &dl_l, Btn {
        glyph: Some("download"),
        h: Some(px(40.0)),
        enabled: !is_busy,
        ..Default::default()
    });
    if dl.clicked {
        let u = url.clone();
        rt.ctl(move |c, v, b| c.video_download(v, b, &u));
    }
    y = by + px(58.0);
    let full_l = t!("video.full");
    if let Some(v) = kit.toggle(pad, y + px(8.0), &full_l, st.ctl.video.full, Tog::default()).flipped {
        st.ctl.video.full = v;
    }
    let lx = pad + px(300.0).max(px(30.0) + T::width(&full_l, T::mono(10.0, false)) + px(30.0));
    if kit.link(lx, y + px(8.0), &t!("video.downloads_folder"), Link { glyph: Some("folder"), ..Default::default() }).0.clicked {
        rt.ctl(|c, v, b| c.video_folder(v, b, "downloads"));
    }
    y += px(48.0);
    // a file
    y = section(kit, &t!("video.sec_file"), pad, y, w);
    if kit.link(pad, y + px(10.0), &t!("video.open_file"), Link { glyph: Some("file"), colour: T::TEXT, ..Default::default() }).0.clicked {
        rt.ctl(|c, v, b| c.video_open_file(v, b));
    }
    y += px(46.0);
    // render
    y = section(kit, &t!("video.sec_render"), pad, y, w);
    let dw = px(220.0);
    let scales: Vec<(String, String)> = SCALES.iter().map(|(s, _)| (s.to_string(), scale_label(s))).collect();
    let scale = pstr(&st.ctl.video.scale);
    let size_l = t!("video.size");
    let a = kit.dropdown(pad, y, dw, &scale, &scales, Drop { label: Some(&size_l), enabled: !is_busy, ..Default::default() });
    if let Some(p) = a.picked {
        st.ctl.video.scale = J::s(&p);
    }
    let styles: Vec<(String, String)> =
        STYLES.iter().map(|(k, l)| (k.to_string(), t_or(&format!("video.style_{l}"), l, &[]))).collect();
    let style = pstr(&st.ctl.video.style);
    let style_l = t!("video.style");
    let a = kit.dropdown(pad + dw + px(16.0), y, dw, &style, &styles, Drop { label: Some(&style_l), enabled: !is_busy, ..Default::default() });
    if let Some(p) = a.picked {
        if let Ok(i) = p.parse::<i64>() {
            st.ctl.video.style = ji(i);
        }
    }
    let render_l = t!("btn.render_video");
    let render_w = bw(&render_l, 290.0, false);
    let (rx, ry) = if 2.0 * dw + px(32.0) + render_w <= w { (pad + 2.0 * dw + px(32.0), y) } else { (pad, y + px(70.0)) };
    let render_tip = t!("video.render_tip");
    let rb = kit.button(rx, ry + px(16.0), render_w, &render_l, Btn {
        glyph: Some("play"),
        h: Some(px(38.0)),
        enabled: !is_busy && known.installed,
        tip: &render_tip,
        ..Default::default()
    });
    if rb.clicked {
        rt.ctl(|c, v, b| c.video_render(v, b));
    }
    if kit.link(rx, ry + px(74.0), &t!("video.rendered_folder"), Link { glyph: Some("folder"), ..Default::default() }).0.clicked {
        rt.ctl(|c, v, b| c.video_folder(v, b, "processed"));
    }
    y = ry + px(110.0);
    // capture
    y = section(kit, &t!("video.sec_capture"), pad, y, w);
    for kind in ["webcam", "screen"] {
        let (items, cur) = if kind == "webcam" {
            (st.ctl.video.cameras.clone(), st.ctl.video.camera.clone())
        } else {
            (st.ctl.video.screens.clone(), st.ctl.video.screen.clone())
        };
        let have = items.as_ref().map(|i| !i.is_empty()).unwrap_or(false);
        let (opts, value): (Vec<(String, String)>, String) = match &items {
            None => (vec![(String::new(), t!("video.looking"))], String::new()),
            Some(i) if i.is_empty() => (vec![(String::new(), t!("video.none_found"))], String::new()),
            Some(i) => (i.iter().map(|x| (pstr(x), pstr(x))).collect(), pstr(&cur)),
        };
        let kind_l = dlss5_i18n::t(&format!("video.{kind}"), &[]);
        let a = kit.dropdown(pad, y, px(420.0), &value, &opts, Drop { label: Some(&kind_l), enabled: have, ..Default::default() });
        if let Some(p) = a.picked {
            if kind == "webcam" {
                st.ctl.video.camera = J::s(&p);
            } else {
                st.ctl.video.screen = J::s(&p);
            }
        }
        let (start_l, stop_l) = (t!("btn.start"), t!("btn.stop"));
        let (start_w, stop_w) = (bw(&start_l, 120.0, false), bw(&stop_l, 110.0, false));
        let (cx, cy) = if px(448.0) + start_w + stop_w <= w { (pad + px(436.0), y) } else { (pad, y + px(62.0)) };
        let sb = kit.button(cx, cy + px(16.0), start_w, &start_l, Btn {
            glyph: Some("play"),
            h: Some(px(38.0)),
            enabled: have && known.installed,
            key: Some(&format!("start|{kind}")),
            ..Default::default()
        });
        if sb.clicked {
            rt.ctl(move |c, v, b| c.capture_start(v, b, kind));
        }
        let xb = kit.button(cx + start_w + px(12.0), cy + px(16.0), stop_w, &stop_l, Btn {
            glyph: Some("close"),
            h: Some(px(38.0)),
            key: Some(&format!("stop|{kind}")),
            ..Default::default()
        });
        if xb.clicked {
            rt.ctl(|c, v, b| c.capture_stop(v, b));
        }
        y = cy + px(76.0);
    }
    if kit.link(pad, y + px(6.0), &t!("video.look_again"), Link { glyph: Some("refresh"), colour: T::DIM, ..Default::default() }).0.clicked {
        rt.ctl(|c, v, b| {
            c.list_sources(v, b)?;
            c.mirror_look(v, b)
        });
    }
    y += px(60.0);
    y = mirror_block(kit, st, rt, pad, y, w);
    y + px(40.0)
}

/// DLSS 5 on any window: a picker of windows and screens, one button whose
/// label is the next step, and one line saying why or what now.
fn mirror_block(kit: &mut Kit, st: &mut rt::St, rt: &Rt, x: f32, y: f32, w: f32) -> f32 {
    let state = st.ctl.mirror_state();
    let mut y = section(kit, &t!("mirror.label"), x, y, w);
    let items = st.ctl.video.mirror_targets.clone();
    let have = items.as_ref().map(|i| !i.is_empty()).unwrap_or(false);
    let (opts, value): (Vec<(String, String)>, String) = match &items {
        None => (vec![(String::new(), t!("video.looking"))], String::new()),
        Some(i) if i.is_empty() => (vec![(String::new(), t!("video.none_found"))], String::new()),
        Some(i) => (i.iter().map(|x| (x.clone(), x.clone())).collect(), st.ctl.video.mirror_target.clone()),
    };
    let free = matches!(state.as_str(), "ready" | "absent" | "error");
    let target_l = t!("mirror.target");
    let a = kit.dropdown(x, y, px(420.0), &value, &opts, Drop {
        label: Some(&target_l),
        enabled: have && free,
        key: Some("mirror-target"),
        ..Default::default()
    });
    if let Some(p) = a.picked {
        st.ctl.video.mirror_target = p;
    }
    let busy = state == "setting up" || state == "starting";
    let (pct, line) = st.ctl.video.mirror_progress.clone().unwrap_or((0, String::new()));
    let (label, glyph, kind) = match state.as_str() {
        "running" => (t!("mirror.stop"), "close", BtnKind::Secondary),
        "setting up" => (format!("{}  \u{b7}  {pct}%", t!("mirror.busy_setup")), "refresh", BtnKind::Secondary),
        "starting" => (format!("{}  \u{b7}  {pct}%", t!("mirror.busy_start")), "refresh", BtnKind::Secondary),
        _ if state == "absent" || matches!(st.ctl.video.mirror_seen, Some((_, false))) => {
            (t!("mirror.setup_start"), "download", BtnKind::Secondary)
        }
        _ => (t!("mirror.start"), "play", BtnKind::Secondary),
    };
    let w0 = bw(&label, 260.0, true).max(bw(&t!("mirror.setup_start"), 260.0, true));
    let (bx, by) = if px(436.0) + w0 <= w { (x + px(436.0), y) } else { (x, y + px(62.0)) };
    let enabled = state == "running" || (free && have);
    let tip = t!("mirror.blurb", hotkey = MIRROR_HOTKEY);
    let h = kit.button(bx, by + px(16.0), w0, &label, Btn {
        glyph: Some(glyph),
        kind,
        h: Some(px(38.0)),
        enabled: enabled || busy,
        progress: busy.then(|| pct.clamp(0, 100) as f32 / 100.0),
        tip: &tip,
        key: Some("mirror-go"),
        ..Default::default()
    });
    if h.clicked && !busy {
        rt.ctl(|c, v, b| c.mirror_go(v, b));
    }
    y = by + px(76.0);
    let (text, colour) = match state.as_str() {
        "running" => (t!("mirror.line_running", target = st.ctl.video.mirror_on, hotkey = MIRROR_HOTKEY), T::OK),
        "setting up" | "starting" => (line, T::DIM),
        "reading" => (t!("video.looking"), T::DIM),
        "refused" => {
            let game = st.ctl.video.mirror_seen.as_ref().map(|s| s.0.clone()).unwrap_or_default();
            (t!("mirror.game_running", game = game), T::AMBER)
        }
        "error" => (st.ctl.video.mirror_error.clone(), T::WARN),
        "ready" => (t!("mirror.line_ready", hotkey = MIRROR_HOTKEY), T::DIM),
        _ => (t!("mirror.line_absent"), T::DIM),
    };
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !text.is_empty() {
        let r = kit.text(x, y, &text, colour, 9.0, false, "nw", Some(w));
        y += r.height().max(px(16.0)) + px(8.0);
    }
    y
}
