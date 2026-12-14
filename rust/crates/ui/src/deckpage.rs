//! The port of core/ui/deckpage.py: DLSS 5 on a Steam Deck.
//!
//! Three things, in the order a Deck owner needs them: the route on the
//! Deck itself (experimental, the estimate in frames per second, the command
//! that installs it, whose work it is), which frame generation the route
//! uses per graphics API (_research/DECK-FG.md), and the side route of
//! streaming a game from this PC through Sunshine or Apollo.
//!
//! The core is reached by Python name (`rt.core().call`): `stream.detect`
//! () -> [server], `stream.notes` (server or null) -> [str],
//! `stream.add_game` / `stream.remove_game` (game, server) -> Change
//! {ok, action, message, backup, steps}. A server is stream.Server's fields
//! as a dict. Which games a server lists for us is read here from its
//! apps.json (ctl_media.stream_listed). On a Steam Deck the window opens
//! here (winapp::open_start, on_deck()).

use std::sync::mpsc::{channel, Receiver, Sender};

use dlss5_ctl::media;
use dlss5_ctl::G;
use dlss5_ctl_game::CoreRef;
use eframe::egui;
use serde_json::{json, Value};

use dlss5_i18n::t;
use crate::kit::{Btn, Drop, Kit, Link};
use crate::rt::{self, Frame, Rt, Win};
use crate::shell::{Cmd, Page, Tag};
use crate::theme::{self as T, px, Rgb};

pub const TRACKING: &str = "https://github.com/Kizzuwatnaa/DLSS5-Autopilot/issues/1099";
const DLSSNR_AMD: &str = "https://github.com/TheAutomatic/DLSSNR-AMD/tree/dlssnr_rdna2_port_evaluation";
const LINUX_DL: &str = "https://github.com/Kizzuwatnaa/DLSS5-Autopilot/releases/latest";
const DECKY_LSFG: &str = "https://github.com/xXJSONDeruloXx/decky-lsfg-vk";
const APOLLO: &str = "https://github.com/ClassicOldSong/Apollo";
const SUNSHINE: &str = "https://github.com/LizardByte/Sunshine";
pub const COMMAND: &str = "dlss5-autopilot-linux deck install <game>";

/// README roadmap: estimate for a game at 40 fps, not measured on a Deck yet
const FPS: [&str; 5] = ["24-26 fps", "30-32 fps", "61-63 fps", "33-34 fps", "66-68 fps"];

/// The estimate strip: (label, value), labels in the window's language.
fn fps_cells() -> Vec<(String, String)> {
    let fg = t!("deck.fps_fg");
    [t!("deck.fps_nr"), t!("deck.fps_2nd"), fg.clone(), t!("deck.fps_3rd"), fg]
        .into_iter()
        .zip(FPS.iter().map(|v| v.to_string()))
        .collect()
}

/// Which frame generation the Deck route uses, per graphics API.
fn fg_rows() -> [(&'static str, String); 2] {
    [("dx12", t!("deck.fg_dx12")), ("dx11 / vulkan", t!("deck.fg_lsfg"))]
}

/// This machine is a Steam Deck (DMI board or product name). DLSS5_DECK=1
/// or 0 decides it for a test.
pub fn on_deck() -> bool {
    match std::env::var("DLSS5_DECK").as_deref() {
        Ok("1") => return true,
        Ok("0") => return false,
        _ => {}
    }
    let (mut product, mut board) = (String::new(), String::new());
    #[cfg(windows)]
    {
        use dlss5_core::winreg as wr;
        if let Ok(k) = wr::open(wr::HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\BIOS", 0x20019) {
            product = wr::query_str(&k, "SystemProductName").unwrap_or_default();
            board = wr::query_str(&k, "BaseBoardProduct").unwrap_or_default();
        }
    }
    #[cfg(not(windows))]
    {
        product = std::fs::read_to_string("/sys/class/dmi/id/product_name").unwrap_or_default();
        board = std::fs::read_to_string("/sys/class/dmi/id/board_name").unwrap_or_default();
    }
    media::is_deck(&product, &board)
}

/// stream.Server as the page reads it
#[derive(Clone, Debug)]
struct Server {
    v: Value,
    kind: String,
    version: String,
    running: bool,
}

/// (the one shown or None, its listed game folders, notes)
type Read = (Option<Server>, Vec<String>, Vec<String>);

enum Msg {
    Read(Read),
}

fn s_of(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

/// on a worker: detect, the server's apps.json, the steps
fn read_server(core: &CoreRef) -> Read {
    let servers: Vec<Value> = match core.call("stream.detect", vec![]) {
        Ok(Value::Array(a)) => a,
        _ => vec![],
    };
    let pick = servers
        .iter()
        .find(|s| s.get("running").and_then(|x| x.as_bool()).unwrap_or(false))
        .or(servers.first())
        .cloned()
        .map(|v| Server { kind: s_of(&v, "kind"), version: s_of(&v, "version"), running: v.get("running").and_then(|x| x.as_bool()).unwrap_or(false), v });
    let mut listed = vec![];
    if let Some(s) = &pick {
        if let Ok(b) = std::fs::read(s_of(&s.v, "apps")) {
            // read as Python's decode("utf-8-sig", "replace")
            let b = b.strip_prefix(b"\xef\xbb\xbf".as_slice()).unwrap_or(&b);
            listed = media::stream_listed(&dlss5_core::py::text::decode_replace(b));
        }
    }
    let notes: Vec<String> = match core.call("stream.notes", vec![pick.as_ref().map(|s| s.v.clone()).unwrap_or(Value::Null)]) {
        Ok(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
        _ => vec![],
    };
    (pick, listed, notes)
}

pub struct DeckPage {
    pub rt: Rt,
    frame: Frame,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    server: Option<Read>,
    reading: bool,
    pick_game: String,
    busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl DeckPage {
    pub fn new(rt: Rt) -> DeckPage {
        let (tx, rx) = channel();
        DeckPage { rt, frame: Frame::default(), tx, rx, server: None, reading: false, pick_game: String::new(), busy: Default::default() }
    }

    fn read(&mut self) {
        if self.reading {
            return;
        }
        self.reading = true;
        start_read(self.rt.core().clone(), self.tx.clone(), self.rt.sh.ctx.clone());
    }
}

fn start_read(core: CoreRef, tx: Sender<Msg>, ctx: egui::Context) {
    let _ = std::thread::Builder::new().name("dlss5-deck-read".into()).spawn(move || {
        let r = read_server(&core);
        let _ = tx.send(Msg::Read(r));
        ctx.request_repaint();
    });
}

fn open_url(url: &str) {
    let u = url.to_string();
    let _ = std::thread::Builder::new().name("dlss5-open-url".into()).spawn(move || {
        let _ = crate::dialogs::open_url(&u);
    });
}

/// Add or remove a game in the server's app list (controller thread: it
/// may show the steps an administrator would need).
fn change(rt: &Rt, tx: &Sender<Msg>, add: bool, g: G, server: Value, busy: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    let tx = tx.clone();
    busy.store(true, std::sync::atomic::Ordering::Relaxed);
    rt.run(move |st, sh| {
        let rt::St { game, app, .. } = st;
        let core = sh.core.clone();
        let gv = dlss5_ctl_game::gj(&g.r());
        let ch = match core.call(if add { "stream.add_game" } else { "stream.remove_game" }, vec![gv, server]) {
            Ok(v) => v,
            Err(e) => json!({"ok": false, "action": "refused", "message": format!("{}: {}", e.cls, e.msg), "steps": []}),
        };
        busy.store(false, std::sync::atomic::Ordering::Relaxed);
        let ok = ch.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
        let msg = s_of(&ch, "message");
        sh.handle.write(&format!("> {}: {msg}", g.name()), if ok { Tag::Ok } else { Tag::Warn });
        sh.handle.status(&msg);
        let mut w = Win::new(sh, Some(game), app);
        if s_of(&ch, "action") == "admin" {
            let steps: Vec<String> = ch.get("steps").and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
            let body = steps.iter().enumerate().map(|(i, s)| format!("{}. {s}", i + 1)).collect::<Vec<_>>().join("\n");
            dlss5_ctl::View::info(&mut w, "deck", &format!("{msg}\n\n{body}"));
        } else if !ok {
            dlss5_ctl::View::info(&mut w, "deck", &msg);
        }
        start_read(core, tx, sh.ctx.clone());
    });
}

impl Page for DeckPage {
    fn name(&self) -> &str {
        "deck"
    }
    fn rail(&self) -> usize {
        5
    }

    fn shown(&mut self) {
        self.read();
    }

    fn draw(&mut self, kit: &mut Kit, _cmds: &mut Vec<Cmd>, width: f32) -> f32 {
        let rt = self.rt.clone();
        let _ = rt.inbox("deck");
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Read(r) => {
                    self.server = Some(r);
                    self.reading = false;
                }
            }
        }
        let tx = self.tx.clone();
        let busy = self.busy.clone();
        let DeckPage { frame, server, pick_game, .. } = self;
        frame.draw(&rt, kit, |kit, st| draw_page(kit, st, &rt, &tx, server, pick_game, &busy, width))
    }
}

fn square(kit: &Kit, x: f32, y: f32, colour: Rgb) {
    kit.rect(x, y - px(4.0), x + px(8.0), y + px(4.0), Some(colour), None);
}

/// a state line a check can read (a Mark control under the words)
fn mark(kit: &mut Kit, label: &str, x: f32, y: f32) {
    let id = kit.id_for(crate::kit::Kind::Mark, label, None);
    let r = crate::kit::tk_rect(x, y - px(8.0), x + px(8.0), y + px(8.0));
    kit.register(id, crate::kit::Kind::Mark, label, r, false);
}

fn section(kit: &mut Kit, pad: f32, y: f32, w: f32, head: &str, tag: &str) -> f32 {
    let f = T::mono(9.0, true);
    kit.text(pad, y, head, T::MUTED, 9.0, true, "w", None);
    let mut x = pad + T::width(head, f) + px(14.0);
    if !tag.is_empty() {
        kit.text(x, y, tag, T::DIM, 8.0, false, "w", None);
        x += T::width(tag, T::mono(8.0, false)) + px(14.0);
    }
    kit.line(x, y, pad + w, y, T::LINE);
    y + px(34.0)
}

/// Readouts in one framed strip: a small label over a value.
fn strip(kit: &mut Kit, pad: f32, y: f32, w: f32, cells: &[(String, String)]) -> f32 {
    let lab = T::mono(8.0, false);
    let val = T::mono(11.0, true);
    let (cpad, h) = (px(16.0), px(56.0));
    let (mut x, mut y, top, mut row_start) = (pad, y, y, true);
    for (label, value) in cells {
        let cw = T::width(value, val).max(T::width(label, lab)) + 2.0 * cpad;
        if !row_start && x + cw > pad + w {
            x = pad;
            y += h;
        }
        if !row_start && x > pad {
            kit.line(x, y + px(10.0), x, y + h - px(10.0), T::LINE);
        }
        kit.text(x + cpad, y + px(17.0), label, T::DIM, 8.0, false, "w", None);
        kit.text(x + cpad, y + px(38.0), value, T::TEXT, 11.0, true, "w", None);
        mark(kit, value, x + cpad, y + px(38.0));
        x += cw;
        row_start = false;
    }
    let right = if y > top { pad + w } else { x };
    kit.rect(pad, top, right, y + h, None, Some(T::LINE));
    y + h + px(22.0)
}

#[allow(clippy::too_many_arguments)]
fn draw_page(kit: &mut Kit, st: &mut rt::St, rt: &Rt, tx: &Sender<Msg>, server: &Option<Read>, pick_game: &mut String,
             busy: &std::sync::Arc<std::sync::atomic::AtomicBool>, width: f32) -> f32 {
    let pad = px(44.0);
    let w = (width - 2.0 * pad).min(px(1100.0));
    kit.text(pad, px(50.0), &t!("title.deck"), T::TEXT, 22.0, true, "w", None);
    kit.text(pad + px(2.0), px(84.0), &t!("deck.sub"), T::MUTED, 10.0, false, "w", None);
    let mut y = px(130.0);

    // --- on the Deck itself: the main route, experimental
    let head = t!("deck.on_deck");
    kit.text(pad, y, &head, T::TEXT, 12.0, true, "w", None);
    let x = pad + T::width(&head, T::mono(12.0, true)) + px(20.0);
    square(kit, x, y, T::UNTRIED);
    kit.text(x + px(16.0), y, &t!("deck.experimental"), T::MUTED, 10.0, false, "w", None);
    y += px(30.0);
    y = strip(kit, pad, y, w, &fps_cells());
    kit.text(pad, y, &T::fit(&t!("deck.estimate"), T::mono(9.0, false), w), T::DIM, 9.0, false, "w", None);
    y += px(34.0);
    let bw = T::width(COMMAND, T::mono(10.0, false)) + px(40.0);
    kit.rect(pad, y, pad + bw, y + px(40.0), Some(T::SURF), Some(T::LINE));
    kit.text(pad + px(20.0), y + px(20.0), COMMAND, T::TEXT, 10.0, false, "w", None);
    let copy = t!("deck.copy");
    let cw = px(110.0).max(T::width(&copy, T::mono(10.0, false)) + px(60.0));
    let h = kit.button(pad + bw + px(12.0), y + px(1.0), cw, &copy, Btn {
        glyph: Some("copy"),
        h: Some(px(38.0)),
        size: 10.0,
        tip: &t!("deck.copy_tip"),
        ..Default::default()
    });
    if h.clicked {
        kit.ctx().copy_text(COMMAND.to_string());
        rt.sh.handle.status(&t!("deck.copied"));
    }
    y += px(62.0);
    let f9 = T::mono(9.0, false);
    let credit = t!("deck.credit");
    let body = kit.measure(&credit, f9, Some(w)).height();
    kit.text(pad, y, &credit, T::MUTED, 9.0, false, "nw", Some(w));
    mark(kit, "credit: TheAutomatic's DLSSNR-AMD, branch dlssnr_rdna2_port_evaluation", pad, y);
    y += body + px(22.0);
    let mut x = pad;
    for (label, url) in [(t!("deck.results"), TRACKING), ("DLSSNR-AMD".to_string(), DLSSNR_AMD), (t!("deck.linux"), LINUX_DL)] {
        let (h, wid) = kit.link(x, y, &label, Link { glyph: Some("link"), colour: T::AMBER, ..Default::default() });
        if h.clicked {
            open_url(url);
        }
        x += wid + px(30.0);
    }
    y += px(54.0);

    // --- frame generation
    y = section(kit, pad, y, w, &t!("deck.fg"), "");
    for (api, what) in fg_rows() {
        kit.text(pad, y, api, T::TEXT, 10.0, true, "w", None);
        kit.text(pad + px(170.0), y, &T::fit(&what, f9, w - px(170.0)), T::MUTED, 9.0, false, "w", None);
        y += px(30.0);
    }
    kit.text(pad, y, &T::fit(&t!("deck.fg_off"), f9, w), T::DIM, 9.0, false, "w", None);
    y += px(30.0);
    let (h, _) = kit.link(pad, y, "decky-lsfg-vk", Link { glyph: Some("link"), colour: T::AMBER, ..Default::default() });
    if h.clicked {
        open_url(DECKY_LSFG);
    }
    y += px(54.0);

    // --- streaming from this PC: a side route
    y = section(kit, pad, y, w, &t!("deck.stream"), &t!("deck.side"));
    let Some((pick, listed, notes)) = server else {
        kit.text(pad, y, &t!("deck.looking"), T::DIM, 9.0, false, "w", None);
        return y + px(30.0) + px(40.0);
    };
    let is_busy = busy.load(std::sync::atomic::Ordering::Relaxed);
    match pick {
        None => {
            square(kit, pad, y, T::DIM);
            kit.text(pad + px(18.0), y, &t!("deck.no_server"), T::MUTED, 10.0, false, "w", None);
            mark(kit, "no Sunshine or Apollo on this PC", pad, y);
            y += px(36.0);
            let mut x = pad;
            for (label, url) in [(t!("deck.get", name = "Apollo"), APOLLO), (t!("deck.get", name = "Sunshine"), SUNSHINE)] {
                let (h, wid) = kit.link(x, y, &label, Link { glyph: Some("download"), colour: T::AMBER, ..Default::default() });
                if h.clicked {
                    open_url(url);
                }
                x += wid + px(30.0);
            }
            y += px(44.0);
        }
        Some(s) => {
            let colour = if s.running { T::OK } else { T::AMBER };
            square(kit, pad, y, colour);
            let name = format!("{} {}", s.kind, s.version).trim().to_string();
            kit.text(pad + px(18.0), y, &name, T::TEXT, 10.0, true, "w", None);
            let state = if s.running { "running" } else { "not running" };
            let said = if s.running { t!("deck.running") } else { t!("deck.not_running") };
            kit.text(pad + px(30.0) + T::width(&name, T::mono(10.0, true)), y, &said, colour, 10.0, false, "w", None);
            mark(kit, &format!("{name} {state}"), pad, y);
            y += px(40.0);
            let games: Vec<G> = st.ctl.lib.all_games.iter().filter(|g| g.has_exe()).cloned().collect();
            let b = rt.backend();
            let names: Vec<String> = games.iter().map(|g| st.ctl.shown_name(b, g)).collect();
            if !games.is_empty() {
                let opts: Vec<(String, String)> = games.iter().zip(&names).map(|(g, n)| (g.folder(), n.clone())).collect();
                if !opts.iter().any(|(v, _)| v == pick_game) {
                    *pick_game = opts[0].0.clone();
                }
                let dw = px(420.0).min(w - px(250.0));
                let a = kit.dropdown(pad, y, dw, pick_game, &opts, Drop { enabled: !is_busy, key: Some("deck-game"), ..Default::default() });
                if let Some(v) = a.picked {
                    *pick_game = v;
                }
                let lab = t!("deck.add", server = s.kind);
                let tip = t!("deck.add_tip", server = s.kind);
                let h = kit.button(pad + dw + px(12.0), y, T::width(&lab, T::mono(10.0, true)) + px(60.0), &lab, Btn {
                    glyph: Some("add"),
                    h: Some(px(38.0)),
                    size: 10.0,
                    enabled: !is_busy,
                    tip: &tip,
                    ..Default::default()
                });
                if h.clicked {
                    if let Some(g) = games.iter().find(|g| g.folder() == *pick_game) {
                        change(rt, tx, true, g.clone(), s.v.clone(), busy.clone());
                    }
                }
                y += px(60.0);
            } else {
                kit.text(pad, y, &t!("deck.no_games"), T::DIM, 9.0, false, "w", None);
                y += px(34.0);
            }
            for key in listed {
                let at = games.iter().position(|g| g.folder() == *key);
                let g = at.map(|i| &games[i]);
                let label = at.map(|i| names[i].clone()).unwrap_or_else(|| key.clone());
                kit.glyph(pad, y, "check", T::OK, 10.0, "w");
                kit.text(pad + px(22.0), y, &T::fit(&label, T::mono(10.0, false), px(460.0)), T::TEXT, 10.0, false, "w", None);
                mark(kit, &format!("listed: {label}"), pad, y);
                if let Some(g) = g {
                    let tip = t!("deck.remove_tip", server = s.kind);
                    let (h, _) = kit.link(pad + px(500.0), y, &t!("deck.remove"), Link { glyph: Some("trash"), tip: &tip, key: Some(&format!("deck-remove|{key}")), ..Default::default() });
                    if h.clicked && !is_busy {
                        change(rt, tx, false, g.clone(), s.v.clone(), busy.clone());
                    }
                }
                y += px(30.0);
            }
            if !listed.is_empty() {
                y += px(10.0);
            }
        }
    }
    if !notes.is_empty() {
        kit.text(pad, y, &t!("deck.steps"), T::MUTED, 9.0, true, "w", None);
        y += px(26.0);
        for (i, line) in notes.iter().enumerate() {
            kit.text(pad, y, &format!("{}.", i + 1), T::DIM, 9.0, false, "nw", None);
            let bh = kit.measure(line, f9, Some(w - px(26.0))).height();
            kit.text(pad + px(26.0), y, line, T::MUTED, 9.0, false, "nw", Some(w - px(26.0)));
            if i == 0 {
                mark(kit, "steps on the deck", pad, y);
            }
            y += bh + px(8.0);
        }
    }
    y + px(10.0) + px(40.0)
}
