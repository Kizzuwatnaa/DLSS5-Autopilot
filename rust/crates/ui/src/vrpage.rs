//! The port of core/ui/vrpage.py: DLSS 5 on what the headset shows, and
//! what that needs.
//!
//! A VR game on OpenXR draws the headset's picture through the OpenXR
//! runtime; the window on the desktop is a mirror of it. A proxy DLL or the
//! Vulkan layer reaches that mirror only, so the headset sees nothing (issue
//! #33). ReShade 6 ships an OpenXR API layer, and that layer is the one
//! thing that reaches the picture the eyes get - registered once per user,
//! not per game.
//!
//! The Python page's worker ("vrfound" on app.q) and its once-per-visit
//! registry read are this page's own threads and channel. The core is
//! reached by Python name through GameControl's Core (`rt.core().call`):
//! `openxr.existing_registration` () -> path or null, `openxr.is_ours`
//! (path) -> bool, `openxr.unregister` () -> bool. The walk for OpenXR's
//! loader is done here, with std::fs, on the worker.

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use dlss5_ctl::G;
use dlss5_ctl_game::{CoreRef, V};
use eframe::egui;
use serde_json::json;

use dlss5_i18n::t;
use crate::kit::{Btn, Kit, Link};
use crate::rt::{self, Frame, Rt, Win};
use crate::shell::{Cmd, Page, Tag};
use crate::theme::{self as T, px, Rgb};

// What a game that goes through OpenXR carries. The loader is the runtime's
// own DLL: a game that ships it asks OpenXR for the headset.
const XR_FILES: [&str; 2] = ["openxr_loader.dll", "openxr_loader64.dll"];

const RESHADE_XR: &str = "https://reshade.me/forum/general-discussion/6451-reshade-in-vr";
const OUR_DOCS: &str = "https://github.com/Kizzuwatnaa/DLSS5-Autopilot/blob/main/docs/vr.md";
// CheekyFoveatedDLSS (GPL-3.0): a second OpenXR layer some people have; it is
// named here as a conflict, never installed or removed by this tool
const CHEEKY: &str = "CheekyFoveatedDLSS";
const CHEEKY_URL: &str = "https://github.com/ClarkCheekyKent/CheekyFoveatedDLSS";

enum Msg {
    Found(HashMap<String, Vec<String>>),
    Layer(Option<String>, bool),
    Cheeky(Vec<(String, u64)>),
}

pub struct VrPage {
    pub rt: Rt,
    frame: Frame,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    /// game install folder -> files found
    found: Option<HashMap<String, Vec<String>>>,
    looking: bool,
    /// the library (its install folders) the last look was for
    looked: Option<Vec<String>>,
    /// (manifest or None, is it ours), read once per visit; None while read
    layer: Option<(Option<String>, bool)>,
    /// CheekyFoveatedDLSS's registered OpenXR manifests (path, value),
    /// read with the layer
    cheeky: Vec<(String, u64)>,
}

impl VrPage {
    pub fn new(rt: Rt) -> VrPage {
        let (tx, rx) = channel();
        VrPage { rt, frame: Frame::default(), tx, rx, found: None, looking: false, looked: None, layer: None, cheeky: vec![] }
    }

    fn read_layer(&mut self) {
        self.layer = None;
        read_layer(self.rt.core().clone(), self.tx.clone(), self.rt.sh.ctx.clone());
    }
}

fn read_layer(core: CoreRef, tx: Sender<Msg>, ctx: egui::Context) {
    let _ = std::thread::Builder::new().name("dlss5-vr-layer".into()).spawn(move || {
        let (where_, ours) = layer_now(&core);
        let _ = tx.send(Msg::Layer(where_, ours));
        let _ = tx.send(Msg::Cheeky(cheeky_now(&core)));
        ctx.request_repaint();
    });
}

fn layer_now(core: &CoreRef) -> (Option<String>, bool) {
    let where_ = match core.call("openxr.existing_registration", vec![]) {
        Ok(V::String(s)) => Some(s),
        _ => None,
    };
    let mut ours = false;
    if let Some(w) = &where_ {
        ours = matches!(core.call("openxr.is_ours", vec![json!(w)]), Ok(V::Bool(true)));
    }
    (where_, ours)
}

/// openxr.cheeky_layers() as [(path, value)]. A backend that does not
/// answer the name yet is skipped for the ported crate itself.
fn cheeky_now(core: &CoreRef) -> Vec<(String, u64)> {
    match core.call("openxr.cheeky_layers", vec![]) {
        Ok(V::Array(l)) => l
            .iter()
            .filter_map(|x| Some((x.get(0)?.as_str()?.to_string(), x.get(1).and_then(|v| v.as_u64()).unwrap_or(1))))
            .collect(),
        Ok(_) => vec![],
        Err(e) if e.cls == "LookupError" => dlss5_installer::openxr().cheeky_layers(),
        Err(_) => vec![],
    }
}

/// The first file named `name` (any case) under `dir`, as its name on disk;
/// symlinked folders are not followed (pathlib's rglob in 3.13).
fn first_hit(dir: &Path, name: &str, end: Instant) -> Option<String> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        if Instant::now() > end {
            return None;
        }
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        let mut subs = vec![];
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let fname = e.file_name().to_string_lossy().to_string();
            if ft.is_dir() {
                subs.push(e.path());
            } else if !ft.is_symlink() && fname.to_lowercase() == name {
                return Some(fname);
            }
        }
        subs.reverse();
        stack.extend(subs);
    }
    None
}

/// game install folder -> the loader files it ships, within one budget for
/// the whole library, like every other walk.
fn walk_games(games: &[String], budget: Duration) -> HashMap<String, Vec<String>> {
    let mut out = HashMap::new();
    let end = Instant::now() + budget;
    for g in games {
        let mut hits: Vec<String> = vec![];
        for name in XR_FILES {
            // the first hit, not every hit
            if let Some(p) = first_hit(Path::new(g), name, end) {
                hits.push(p);
            }
            if Instant::now() > end {
                break;
            }
        }
        if Instant::now() > end {
            break;
        }
        if !hits.is_empty() {
            hits.sort();
            hits.dedup();
            out.insert(g.clone(), hits);
        }
    }
    out
}

fn open_url(url: &str) {
    let u = url.to_string();
    let _ = std::thread::Builder::new().name("dlss5-open-url".into()).spawn(move || {
        let _ = crate::dialogs::open_url(&u);
    });
}

impl Page for VrPage {
    fn name(&self) -> &str {
        "vr"
    }
    fn rail(&self) -> usize {
        4
    }

    fn shown(&mut self) {
        self.read_layer();
        // the look itself starts in draw, once the library it is for is known
        // (it may still be loading), and again when the library changes
    }

    fn draw(&mut self, kit: &mut Kit, _cmds: &mut Vec<Cmd>, width: f32) -> f32 {
        let rt = self.rt.clone();
        let _ = rt.inbox("vr");
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Found(f) => {
                    self.found = Some(f);
                    self.looking = false;
                }
                Msg::Layer(w, o) => self.layer = Some((w, o)),
                Msg::Cheeky(c) => self.cheeky = c,
            }
        }
        let tx = self.tx.clone();
        let VrPage { frame, found, looking, looked, layer, cheeky, .. } = self;
        frame.draw(&rt, kit, |kit, st| {
            // Which games carry OpenXR's loader - a folder walk, so on a worker.
            let games: Vec<String> = st.ctl.lib.all_games.iter().map(|g| g.install_dir()).filter(|d| !d.is_empty()).collect();
            if !*looking && looked.as_ref() != Some(&games) {
                *looked = Some(games.clone());
                *looking = true;
                let (tx, ctx) = (tx.clone(), kit.ctx());
                let _ = std::thread::Builder::new().name("dlss5-vr-look".into()).spawn(move || {
                    let out = walk_games(&games, Duration::from_secs(20));
                    let _ = tx.send(Msg::Found(out));
                    ctx.request_repaint();
                });
            }
            draw_page(kit, st, &rt, &tx, found, *looking, layer, cheeky, width)
        })
    }
}

/// Take ReShade's OpenXR layer out of this user's registration (controller
/// thread: it asks).
fn remove_layer(rt: &Rt, tx: &Sender<Msg>) {
    let tx = tx.clone();
    rt.run(move |st, sh| {
        let rt::St { game, app, .. } = st;
        let mut w = Win::new(sh, Some(game), app);
        let core = sh.core.clone();
        let where_ = match core.call("openxr.existing_registration", vec![]) {
            Ok(V::String(s)) => Some(s),
            _ => None,
        };
        let Some(where_) = where_ else {
            dlss5_ctl::View::info(&mut w, &t!("title.vr"), &t!("vr.none_body"));
            return;
        };
        if !matches!(core.call("openxr.is_ours", vec![json!(where_)]), Ok(V::Bool(true))) {
            dlss5_ctl::View::info(&mut w, &t!("title.vr"), &t!("vr.not_ours_body", path = where_));
            return;
        }
        if !dlss5_ctl::View::ask(&mut w, &t!("title.vr"), &t!("vr.remove_ask"), &t!("btn.remove"), &t!("btn.keep"), true) {
            return;
        }
        let gone = match core.call("openxr.unregister", vec![]) {
            Ok(v) => v.as_bool().unwrap_or(false),
            Err(e) => {
                // Python let this raise into Tk's handler
                sh.backend.log_exception(&format!("removing the OpenXR layer: {}: {}", e.cls, e.msg));
                false
            }
        };
        sh.handle.write(
            &format!("> the OpenXR layer registration was {}", if gone { "removed" } else { "not found" }),
            if gone { Tag::Ok } else { Tag::Warn },
        );
        sh.handle.status(&if gone { t!("vr.status_out") } else { t!("vr.status_nothing") });
        read_layer(core, tx, sh.ctx.clone());
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_page(kit: &mut Kit, st: &mut rt::St, rt: &Rt, tx: &Sender<Msg>, found: &Option<HashMap<String, Vec<String>>>,
             looking: bool, layer: &Option<(Option<String>, bool)>, cheeky: &[(String, u64)], width: f32) -> f32 {
    let pad = px(44.0);
    let w = (width - 2.0 * pad).min(px(1100.0));
    kit.text(pad, px(50.0), &t!("title.vr"), T::TEXT, 22.0, true, "w", None);
    kit.text(pad + px(2.0), px(84.0), &t!("page.vr_sub"), T::MUTED, 10.0, false, "w", None);
    let mut y = px(130.0);

    // --- what is registered right now, read once per visit and after
    // anything that changes it, never on every redraw (a worker reads it)
    let (state, colour, detail, ours) = match layer {
        None => (t!("vr.reading"), T::DIM, String::new(), false),
        Some((None, _)) => (t!("vr.not_registered"), T::DIM, t!("vr.not_registered_detail"), false),
        Some((Some(wh), true)) => (t!("vr.registered"), T::OK, wh.clone(), true),
        Some((Some(wh), false)) => (t!("vr.registered_reshade"), T::AMBER, t!("vr.foreign_detail", path = wh), false),
    };
    y = card(kit, pad, y, w, &t!("vr.layer_head"), &state, colour, &detail, &[]);
    if ours {
        let label = t!("btn.remove_layer");
        let remove_tip = t!("vr.remove_tip");
        let h = kit.button(pad, y, T::width(&label, T::mono(10.0, true)) + px(70.0), &label, Btn {
            glyph: Some("trash"),
            h: Some(px(38.0)),
            size: 10.0,
            tip: &remove_tip,
            ..Default::default()
        });
        if h.clicked {
            remove_layer(rt, tx);
        }
        y += px(58.0);
    }

    // --- CheekyFoveatedDLSS's own OpenXR layer: it loads into every OpenXR
    // game beside ReShade's, so a person installing VR here must know it is
    // there. Nothing at all when it is not.
    if !cheeky.is_empty() {
        let rows: Vec<(String, Rgb)> = cheeky
            .iter()
            .map(|(p, v)| {
                let on = *v == 0;
                (format!("{p}  \u{b7}  {}", if on { t!("vr.cheeky_on") } else { t!("vr.cheeky_off") }), if on { T::AMBER } else { T::DIM })
            })
            .collect();
        y = card(kit, pad, y, w, CHEEKY, &t!("vr.cheeky_state"), T::AMBER, &t!("vr.cheeky_detail"), &rows);
        let (h, _) = kit.link(pad, y, &t!("vr.cheeky_link"), Link { glyph: Some("link"), colour: T::AMBER, key: Some("cheeky-link"), ..Default::default() });
        if h.clicked {
            open_url(CHEEKY_URL);
        }
        y += px(40.0);
    }

    // --- the games that go through OpenXR at all
    y += px(10.0);
    let head = t!("page.vr_games");
    kit.text(pad, y, &head, T::MUTED, 9.0, true, "w", None);
    kit.line(pad + T::width(&head, T::mono(9.0, true)) + px(14.0), y, pad + w, y, T::LINE);
    y += px(30.0);
    match found {
        None => {
            kit.text(pad, y, &(if looking { t!("page.reading_library") } else { t!("vr.nothing_read") }), T::DIM, 9.0, false, "w", None);
            y += px(30.0);
        }
        Some(f) if f.is_empty() => {
            let r = kit.text(pad, y, &t!("vr.no_loader"), T::DIM, 9.0, false, "nw", Some(w));
            y += r.height().max(px(16.0)) + px(20.0);
        }
        Some(f) => {
            let games: Vec<G> = st.ctl.lib.all_games.clone();
            let game_tip = t!("vr.game_tip");
            for g in &games {
                let Some(hits) = f.get(&g.install_dir()).filter(|h| !h.is_empty()) else { continue };
                let (h, _) = kit.link(pad, y, &T::fit(&g.name(), T::mono(10.0, false), px(420.0)), Link {
                    glyph: Some("game"),
                    colour: T::TEXT,
                    size: 10.0,
                    tip: &game_tip,
                    key: Some(&format!("vrgame|{}", g.folder())),
                    ..Default::default()
                });
                if h.clicked {
                    let g = g.clone();
                    rt.ctl(move |_c, v, _b| {
                        v.open_game(&g);
                        Ok(())
                    });
                }
                kit.text(pad + px(460.0), y, &hits.join(", "), T::DIM, 9.0, false, "w", None);
                y += px(30.0);
            }
            y += px(10.0);
        }
    }

    // --- what is known and what is not
    y += px(10.0);
    y = card(kit, pad, y, w, &t!("vr.proven_head"), &t!("vr.proven_state"), T::WARN, &t!("vr.proven_detail"), &[]);
    let mut x = pad;
    for (label, url) in [(t!("vr.link_reshade"), RESHADE_XR), (t!("vr.link_docs"), OUR_DOCS)] {
        let (h, wid) = kit.link(x, y, &label, Link { glyph: Some("link"), colour: T::AMBER, ..Default::default() });
        if h.clicked {
            open_url(url);
        }
        x += wid + px(30.0);
    }
    y += px(40.0);
    y + px(40.0)
}

/// A block: a heading, one word of state in its colour, the why under it
/// over as many rows as it needs, then `rows` (text, colour) one line each.
/// Measured before it is drawn, so the background is the right height the
/// first time.
#[allow(clippy::too_many_arguments)]
fn card(kit: &mut Kit, x: f32, y: f32, w: f32, head: &str, state: &str, colour: Rgb, detail: &str, rows: &[(String, Rgb)]) -> f32 {
    let text = detail.split_whitespace().collect::<Vec<_>>().join(" ");
    let f9 = T::mono(9.0, false);
    let wrap = w - px(40.0);
    let body = if text.is_empty() { 0.0 } else { kit.measure(&text, f9, Some(wrap)).height() };
    let bottom = y + px(52.0) + body + px(18.0) + rows.len() as f32 * px(22.0);
    kit.rect(x, y, x + w, bottom, Some(T::SURF), None);
    kit.rect(x, y, x + px(3.0), bottom, Some(colour), None);
    kit.text(x + px(20.0), y + px(26.0), head, T::TEXT, 10.0, true, "w", None);
    kit.text(x + px(20.0) + T::width(head, T::mono(10.0, true)) + px(20.0), y + px(26.0), state, colour, 10.0, false, "w", None);
    if !text.is_empty() {
        kit.text(x + px(20.0), y + px(44.0), &text, T::MUTED, 9.0, false, "nw", Some(wrap));
    }
    let mut ry = y + px(44.0) + body + px(20.0);
    for (line, ink) in rows {
        kit.text(x + px(20.0), ry, &T::fit(line, f9, wrap), *ink, 9.0, false, "w", None);
        ry += px(22.0);
    }
    bottom + px(16.0)
}
