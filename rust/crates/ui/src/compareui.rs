//! The before/after window: two ReShade screenshots side by side
//! (core/compareui.py), plus compare.py's PNG export (`export_side_by_side`,
//! `_load_capped`), which Python did with Tk's photo image and is done here
//! with GDI+.
//!
//! Python opened a Toplevel. Here it is an in-window overlay: a card over a
//! dim, modal, closed by Esc, a click on the dim or its "close" button. It
//! only reads files, so it is safe to leave open while the game runs;
//! "refresh" picks up new shots. The file walk, the pairing and the picture
//! decoding run on a worker thread; the UI thread only makes the textures.
//!
//! The decisions (which files, which pair, the times, the key, the folder,
//! the export name) are dlss5-compare's.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;

use dlss5_compare as compare;
use eframe::egui::{self, Align2, Color32, ColorImage, Id, Order, Pos2, Rect, Sense, TextureHandle, TextureOptions, Vec2};
use windows_sys::Win32::Graphics::GdiPlus as gp;

use crate::kit::{Area, Btn, Kit, Layer, LayerKind, View};
use crate::rt::Rt;
use crate::shell::Shell;
use crate::theme::{self as T, px};

pub const TOGGLE_KEY: &str = "F6";
const LAYER: &str = "compareui";
const LABELS: [&str; 2] = ["DLSS 5 off", "DLSS 5 on"];
/// The longest side a shown texture keeps; a bigger shot is subsampled on
/// the worker first (no pane is that big, and a GPU texture has a limit).
const TEX_MAX: usize = 4096;

// ================================================================ state

struct Found {
    path: String,
    name: String,
    when: String,
    taken: f64,
    /// (picture, original width, original height); None when not a PNG or unreadable
    img: Option<(ColorImage, usize, usize)>,
}

enum Msg {
    Loaded { gen: u64, files: usize, key: String, save: String, shots: Vec<Found> },
    Exported(Result<String, String>),
}

struct Shot {
    path: String,
    name: String,
    when: String,
    taken: f64,
    tex: Option<(TextureHandle, usize, usize)>,
}

struct Cmp {
    dir: String,
    name: String,
    gen: u64,
    loading: bool,
    loaded_once: bool,
    files: usize,
    key: String,
    save: String,
    shots: Vec<Shot>,
    status: String,
    exporting: bool,
    /// how far the help card is scrolled
    help_scroll: f32,
    /// the kit layer was pushed: its going away means closed
    layer_seen: bool,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    ctx: egui::Context,
}

static STATE: Mutex<Option<Cmp>> = Mutex::new(None);

fn state() -> std::sync::MutexGuard<'static, Option<Cmp>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// compareui.show: open (or re-open for another game) the before/after card.
/// UI thread (UiCmd::OpenCompare).
pub fn open(rt: &Rt, dir: &str, name: &str) {
    let (tx, rx) = channel();
    let mut c = Cmp {
        dir: dir.to_string(),
        name: name.to_string(),
        gen: 0,
        loading: false,
        loaded_once: false,
        files: 0,
        key: String::new(),
        save: String::new(),
        shots: Vec::new(),
        status: String::new(),
        exporting: false,
        help_scroll: 0.0,
        layer_seen: false,
        tx,
        rx,
        ctx: rt.sh.ctx.clone(),
    };
    refresh(&mut c);
    *state() = Some(c);
    rt.sh.ctx.request_repaint();
}

pub fn is_open() -> bool {
    state().is_some()
}

/// Close it (Esc, the dim, "close"; the app may call it when the window closes).
pub fn close() {
    *state() = None;
}

// ================================================================ refresh

fn refresh(c: &mut Cmp) {
    c.gen += 1;
    c.loading = true;
    let (gen, dir, tx, ctx) = (c.gen, c.dir.clone(), c.tx.clone(), c.ctx.clone());
    let _ = std::thread::Builder::new().name("dlss5-compare".into()).spawn(move || {
        let files = compare::find_screenshots(&dir).unwrap_or_default();
        let key = compare::screenshot_key(&dir);
        let save = compare::save_path(&dir);
        let mut shots = Vec::new();
        if let Ok(Some((a, b))) = compare::pair(&files) {
            for p in [a, b] {
                let img = if compare::is_png(&p) { decode(Path::new(&p)) } else { None };
                shots.push(Found {
                    name: Path::new(&p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    when: compare::when(&p).unwrap_or_default(),
                    taken: compare::taken(&p).unwrap_or(0.0),
                    path: p,
                    img,
                });
            }
        }
        let _ = tx.send(Msg::Loaded { gen, files: files.len(), key, save, shots });
        ctx.request_repaint();
    });
}

fn take(c: &mut Cmp) -> Option<String> {
    let mut line = None;
    while let Ok(m) = c.rx.try_recv() {
        match m {
            Msg::Loaded { gen, files, key, save, shots } => {
                if gen != c.gen {
                    continue; // an older refresh
                }
                c.loading = false;
                c.loaded_once = true;
                c.files = files;
                c.key = key;
                c.save = save;
                c.shots = shots
                    .into_iter()
                    .enumerate()
                    .map(|(i, f)| Shot {
                        tex: f.img.map(|(im, w, h)| {
                            let opts = TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR };
                            (c.ctx.load_texture(format!("compareui-{gen}-{i}"), im, opts), w, h)
                        }),
                        path: f.path,
                        name: f.name,
                        when: f.when,
                        taken: f.taken,
                    })
                    .collect();
                if c.shots.len() == 2 {
                    fill_text(c);
                } else {
                    c.status.clear();
                }
            }
            Msg::Exported(r) => {
                c.exporting = false;
                c.status = match r {
                    Ok(name) => format!("saved {name} next to the screenshots"),
                    Err(e) => format!("export failed: {e}"),
                };
                line = Some(format!("before / after: {}", c.status));
            }
        }
    }
    line
}

fn help_text(c: &Cmp) -> String {
    let n = c.files;
    let why = if n == 0 {
        "no screenshots found yet".to_string()
    } else {
        format!(
            "{n} screenshot{} found, but none two taken within {} minutes of each other",
            if n != 1 { "s" } else { "" },
            compare::PAIR_WINDOW as i64 / 60
        )
    };
    let key = &c.key;
    format!(
        "{why}\n\nhow to make a pair:\n   1. in the game, switch neural rendering off (F6 on the feeder, F5 on native and bridge)\n   2. press {key} - ReShade saves a screenshot\n   3. switch it back on\n   4. press {key} again, then hit refresh here\n\nscreenshots land in:\n   {}\n\nthe screenshot key and folder are ReShade's own - change them in ReShade's overlay under settings.\nset the format to PNG there; this window cannot decode JPG or BMP.",
        c.save
    )
}

fn fill_text(c: &mut Cmp) {
    let gap = (c.shots[1].taken - c.shots[0].taken).abs();
    c.status = format!(
        "{} screenshots in {}   -   the two newest, {} s apart. not sure which is which? swap.",
        c.files, c.save, gap as i64
    );
}

fn pane_text(c: &Cmp, i: usize) -> (String, String, String) {
    let Some(s) = c.shots.get(i) else { return Default::default() };
    let extra = s.tex.as_ref().map(|(_, w, h)| format!("   {w}x{h}")).unwrap_or_default();
    (LABELS[i].to_string(), s.name.clone(), s.when.clone() + &extra)
}

fn swap(c: &mut Cmp) {
    if c.shots.len() != 2 {
        return;
    }
    c.shots.reverse();
    fill_text(c);
}

fn export(c: &mut Cmp) {
    if c.shots.len() != 2 || c.shots.iter().any(|s| s.tex.is_none()) || c.exporting {
        return;
    }
    let (a, b) = (c.shots[0].path.clone(), c.shots[1].path.clone());
    let out = match compare::export_name(&c.dir) {
        Ok(o) => o,
        Err(e) => {
            c.status = format!("export failed: {e:?}");
            return;
        }
    };
    c.exporting = true;
    c.status = "writing combined png...".into();
    let (tx, ctx) = (c.tx.clone(), c.ctx.clone());
    let _ = std::thread::Builder::new().name("dlss5-compare-export".into()).spawn(move || {
        let r = export_side_by_side(Path::new(&a), Path::new(&b), &out, compare::EXPORT_MAX_W as usize)
            .map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        let _ = tx.send(Msg::Exported(r));
        ctx.request_repaint();
    });
}

fn open_folder(path: String) {
    // os.startfile; errors are ignored as in Python
    let _ = std::thread::Builder::new().name("dlss5-open-folder".into()).spawn(move || {
        let _ = crate::dialogs::open_url(&path);
    });
}

// ================================================================ drawing

/// Every frame, after the shell drew (winapp's `after` hook). Nothing when
/// closed. The shell saw the frame's input first: its Esc closes the top
/// kit layer, which is this card's when nothing is above it.
pub fn draw(shell: &mut Shell, ctx: &egui::Context) {
    let mut g = state();
    let Some(c) = g.as_mut() else {
        shell.kit.remove(LAYER);
        return;
    };
    if let Some(line) = take(c) {
        shell.write(&line, crate::shell::Tag::Plain);
    }
    let full = ctx.content_rect();
    if c.layer_seen && !shell.kit.is_open(LAYER) {
        // Esc (or anything else that closes the top layer) closed it
        *g = None;
        ctx.request_repaint();
        return;
    }
    hold_layer(shell, full);
    c.layer_seen = true;
    if shell.dialog_open() {
        return; // a question over the card has the window
    }
    let (rw, rh) = (full.width(), full.height());
    // The Tk window was 80% x 70% of the screen beside the main one; inside
    // the window the card takes most of it, never less than Tk's minimum
    // where the window has the room, and always some dim around it to click.
    let w = (rw * 0.92).floor().max(px(720.0).min(rw - 2.0 * px(8.0))).floor();
    let h = (rh * 0.9).floor().max(px(420.0).min(rh - 2.0 * px(8.0))).floor();
    let card = Rect::from_min_size(Pos2::new(full.min.x + ((rw - w) / 2.0).floor(), full.min.y + ((rh - h) / 2.0).floor()), Vec2::new(w, h));
    let mut act: Option<&'static str> = None;
    let wheel = ctx.input(|i| {
        let over = i.pointer.hover_pos().is_some_and(|p| card.contains(p));
        let mut d = 0.0f32;
        for e in &i.events {
            if let egui::Event::MouseWheel { unit, delta, .. } = e {
                d += match unit {
                    egui::MouseWheelUnit::Line => delta.y * px(90.0),
                    egui::MouseWheelUnit::Page => delta.y * 3.0 * px(90.0),
                    egui::MouseWheelUnit::Point => delta.y,
                };
            }
        }
        if over { d } else { 0.0 }
    });
    egui::Area::new(Id::unique("compareui-area")).order(Order::Foreground).fixed_pos(full.min).show(ctx, |ui| {
        ui.set_min_size(full.size());
        ui.set_clip_rect(full);
        ui.painter().rect_filled(full, 0.0, Color32::from_rgba_unmultiplied(0, 0, 0, 140));
        let scrim = ui.interact(full, Id::unique("compareui-scrim"), Sense::click());
        let _card = ui.interact(card, Id::unique("compareui-card"), Sense::click());
        let mut k = Kit::new(ui, &mut shell.kit, Area::Overlay, View { clip: card, origin: card.min });
        k.rect(0.0, 0.0, w - 1.0, h - 1.0, Some(T::BG), Some(T::LINE));
        if let Some(a) = draw_card(c, &mut k, w, h, wheel) {
            act = Some(a);
        }
        if act.is_none() && scrim.clicked() {
            act = Some("close");
        }
    });
    match act {
        Some("close") => {
            *g = None;
            shell.kit.remove(LAYER);
        }
        Some("refresh") => refresh(c),
        Some("open folder") => open_folder(compare::save_path(&c.dir)),
        Some("export png") => export(c),
        Some("swap") => swap(c),
        _ => {}
    }
    if act.is_some() {
        ctx.request_repaint();
    }
}

fn draw_card(c: &mut Cmp, k: &mut Kit, width: f32, height: f32, wheel: f32) -> Option<&'static str> {
    let mut act = None;
    let (pad, mid) = (px(20.0), px(34.0));
    let (bh, gap) = (px(36.0), px(8.0));
    // ---- the top bar (Python's _draw_top)
    let paired = c.shots.len() == 2;
    let can_export = paired && c.shots.iter().all(|s| s.tex.is_some()) && !c.exporting;
    let buttons: [(&'static str, &str, bool, &str); 5] = [
        ("close", "close", true, "cmp-close"),
        ("refresh", "refresh", true, "cmp-refresh"),
        ("open folder", "folder", true, "cmp-folder"),
        ("export png", "save", can_export, "cmp-export"),
        ("swap", "compare", paired, "cmp-swap"),
    ];
    // Right to left as in Python. Where the row has no room for the next one
    // (at 350% the five do not fit beside the title, nor in one row), it
    // starts a row under the last: a button off the card cannot be pressed.
    let title_f = T::mono(14.0, true);
    let nx = pad + T::width("before / after", title_f) + px(16.0);
    let mut x = width - pad;
    let mut row = 0usize;
    let mut first_x = x; // where row 0 ended: the name's room
    for (label, glyph, on, key) in buttons {
        let bw = T::width(label, T::mono(10.0, false)) + px(58.0);
        let limit = if row == 0 { nx } else { pad };
        if x - bw < limit && x < width - pad {
            row += 1;
            x = width - pad;
        }
        x -= bw;
        let y = mid - bh / 2.0 + row as f32 * (bh + gap);
        let hit = k.button(x, y, bw, label, Btn { glyph: Some(glyph), h: Some(bh), enabled: on, size: 10.0, key: Some(key), ..Default::default() });
        if hit.clicked && on {
            act = Some(label);
        }
        x -= gap;
        if row == 0 {
            first_x = x;
        }
    }
    k.text(pad, mid, "before / after", T::TEXT, 14.0, true, "w", None);
    let room = first_x - nx - px(12.0);
    if room > px(30.0) {
        k.text(nx, mid + px(2.0), &T::fit(&c.name, T::mono(10.0, false), room), T::MUTED, 10.0, false, "w", None);
    }
    let top = px(68.0) + row as f32 * (bh + gap);
    // ---- the status line (wraps to the card)
    let sf = T::mono(9.0, false);
    let sw = (width - 2.0 * pad).max(1.0);
    let line9 = crate::fonts::tk_px(sf).linespace;
    let status = if c.loading && !c.loaded_once { "looking for screenshots..." } else { c.status.as_str() };
    let sh = if status.is_empty() { line9 } else { k.measure(status, sf, Some(sw)).height().max(line9) };
    let sy = height - px(14.0) - sh;
    k.text_font(pad, sy, status, T::MUTED.c(), sf, "nw", Some(sw));
    // ---- the body
    let (bx1, by1, bx2, by2) = (pad, top, width - pad, sy - px(8.0));
    let bw = (bx2 - bx1).max(1.0);
    if !c.loaded_once {
        return act;
    }
    if !paired {
        k.rect(bx1, by1, bx2, by2, Some(T::SURF), None);
        // the help is clipped to its card and scrolls with the wheel where
        // it is taller (350% on a 1080p screen)
        let text = help_text(c);
        let f = T::mono(10.0, false);
        let wrap = (bw - px(56.0)).max(1.0);
        let th = k.measure(&text, f, Some(wrap)).height() + px(48.0);
        let room = (th - (by2 - by1)).max(0.0);
        c.help_scroll = (c.help_scroll - wheel).clamp(0.0, room).round();
        let clip = Rect::from_min_max(k.view.to_screen(bx1, by1), k.view.to_screen(bx2, by2)).intersect(k.view.clip);
        let origin = k.view.origin - Vec2::new(0.0, c.help_scroll);
        let layer = k.ui.layer_id();
        let mut cui = k.ui.new_child(egui::UiBuilder::new().max_rect(clip).layer_id(layer));
        cui.set_clip_rect(clip);
        let ck = Kit::new(&mut cui, &mut *k.st, Area::Overlay, View { clip, origin });
        ck.text_font(bx1 + px(28.0), by1 + px(24.0), &text, T::TEXT.c(), f, "nw", Some(wrap));
        if room > 0.0 {
            let vh = by2 - by1;
            let t = (vh / th * vh).max(px(24.0));
            let y0 = by1 + (c.help_scroll / room) * (vh - t);
            k.rect(bx2 - px(4.0), y0, bx2 - px(1.0), y0 + t, Some(T::LINE), None);
        }
        return act;
    }
    let half = (bw / 2.0).floor();
    for i in 0..2 {
        let (x1, x2) = if i == 0 { (bx1, bx1 + half - px(6.0)) } else { (bx1 + half + px(6.0), bx2) };
        draw_pane(c, k, i, x1, by1, x2, by2);
    }
    act
}

fn draw_pane(c: &Cmp, k: &mut Kit, i: usize, ox: f32, oy: f32, ox2: f32, oy2: f32) {
    k.rect(ox, oy, ox2, oy2, Some(T::SURF), None);
    let pad = px(14.0);
    let (pw, ph) = ((ox2 - ox).max(1.0), (oy2 - oy).max(1.0));
    let (head, name, when) = pane_text(c, i);
    let room = (pw - 2.0 * pad).max(1.0);
    let hf = T::mono(11.0, true);
    let nf = T::mono(9.0, false);
    k.text_font(ox + pad, oy + px(24.0), &T::fit(&head, hf, room), T::AMBER.c(), hf, "w", None);
    k.text_font(ox + pad, oy + ph - px(40.0), &T::fit(&name, nf, room), T::TEXT.c(), nf, "w", None);
    k.text_font(ox + pad, oy + ph - px(20.0), &T::fit(&when, nf, room), T::DIM.c(), nf, "w", None);
    let (x1, y1, x2, y2) = (pad, px(44.0), pw - pad, ph - px(56.0));
    let (cw, ch) = ((x2 - x1).max(1.0), (y2 - y1).max(1.0));
    k.rect(ox + x1, oy + y1, ox + x2, oy + y2, Some(T::BG), None);
    let (cx, cy) = (ox + x1 + (cw / 2.0).floor(), oy + y1 + (ch / 2.0).floor());
    match c.shots.get(i).and_then(|s| s.tex.as_ref()) {
        None => {
            let f = T::mono(10.0, false);
            let ls = crate::fonts::tk_px(f).linespace;
            let lines = ["png only - set ReShade to PNG", "(overlay > settings > screenshot format)"];
            for (n, l) in lines.iter().enumerate() {
                k.text_font(cx, cy + (n as f32 - 0.5) * ls, l, T::DIM.c(), f, "center", None);
            }
        }
        Some((tex, w, h)) => {
            // Tk shrank by a whole factor: slightly small rather than
            // cropped, the right side to err on for a comparison.
            let (w, h) = (*w as f32, *h as f32);
            let f = (w / cw).ceil().max((h / ch).ceil()).max(1.0);
            let (sw, sh) = ((w / f).ceil(), (h / f).ceil());
            k.image(tex.id(), cx, cy, sw, sh, Align2::CENTER_CENTER);
        }
    }
}

/// The card is a modal layer of the kit: the shell's Backspace, a page's
/// keys and the "click on empty page" rule see it and leave the page alone.
fn hold_layer(shell: &mut Shell, full: Rect) {
    if shell.kit.is_open(LAYER) {
        shell.kit.set_rect(LAYER, full);
    } else {
        shell.kit.push(Layer { tag: LAYER.into(), opener: None, modal: true, kind: LayerKind::Panel, rect: full, area: Area::Overlay });
    }
}

// ================================================================ pictures (GDI+)

use crate::imaging::gdip;

fn wide(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

const ARGB32: i32 = 0x0026_200A;
/// image/png
const PNG_ENCODER: windows_sys::core::GUID = windows_sys::core::GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);

/// A PNG file as BGRA rows (top-down, 4 bytes a pixel), w, h. Tk's photo
/// image read PNG only, so anything without the PNG signature is refused
/// even where GDI+ could read it.
fn bgra(path: &Path) -> Result<(Vec<u8>, usize, usize), String> {
    let refuse = || format!("couldn't recognize data in image file \"{}\"", path.display());
    let mut sig = [0u8; 8];
    {
        use std::io::Read;
        let mut f = std::fs::File::open(path).map_err(|e| format!("couldn't open \"{}\": {e}", path.display()))?;
        f.read_exact(&mut sig).map_err(|_| refuse())?;
    }
    if sig != [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a] || !gdip() {
        return Err(refuse());
    }
    let w = wide(path);
    unsafe {
        let mut bmp: *mut gp::GpBitmap = std::ptr::null_mut();
        if gp::GdipCreateBitmapFromFile(w.as_ptr(), &mut bmp) != 0 || bmp.is_null() {
            return Err(refuse());
        }
        let (mut iw, mut ih) = (0u32, 0u32);
        gp::GdipGetImageWidth(bmp as *mut gp::GpImage, &mut iw);
        gp::GdipGetImageHeight(bmp as *mut gp::GpImage, &mut ih);
        let (iw, ih) = (iw as usize, ih as usize);
        let mut out = Vec::new();
        if iw > 0 && ih > 0 {
            let mut d: gp::BitmapData = std::mem::zeroed();
            let r = gp::Rect { X: 0, Y: 0, Width: iw as i32, Height: ih as i32 };
            if gp::GdipBitmapLockBits(bmp, &r, 1, ARGB32, &mut d) == 0 {
                let stride = d.Stride.unsigned_abs() as usize;
                let raw = std::slice::from_raw_parts(d.Scan0 as *const u8, stride * ih);
                out.reserve(iw * ih * 4);
                for y in 0..ih {
                    out.extend_from_slice(&raw[y * stride..y * stride + iw * 4]);
                }
                gp::GdipBitmapUnlockBits(bmp, &mut d);
            }
        }
        gp::GdipDisposeImage(bmp as *mut gp::GpImage);
        if out.is_empty() {
            return Err(refuse());
        }
        Ok((out, iw, ih))
    }
}

/// Tk's `subsample f f`: every f-th pixel of every f-th row, from the first.
fn subsample(buf: &[u8], w: usize, h: usize, f: usize) -> (Vec<u8>, usize, usize) {
    if f <= 1 {
        return (buf.to_vec(), w, h);
    }
    let (nw, nh) = (w.div_ceil(f), h.div_ceil(f));
    let mut out = Vec::with_capacity(nw * nh * 4);
    for y in 0..nh {
        let row = &buf[y * f * w * 4..];
        for x in 0..nw {
            out.extend_from_slice(&row[x * f * 4..x * f * 4 + 4]);
        }
    }
    (out, nw, nh)
}

/// A shot for the pane: the picture (capped at TEX_MAX a side) and its
/// original size, for the "WxH" under it.
fn decode(path: &Path) -> Option<(ColorImage, usize, usize)> {
    let (buf, w, h) = bgra(path).ok()?;
    let f = w.div_ceil(TEX_MAX).max(h.div_ceil(TEX_MAX)).max(1);
    let (mut s, sw, sh) = subsample(&buf, w, h, f);
    drop(buf);
    for px in s.chunks_exact_mut(4) {
        px.swap(0, 2); // BGRA -> RGBA
    }
    Some((ColorImage::from_rgba_unmultiplied([sw, sh], &s), w, h))
}

/// compare._load_capped: the shot, subsampled by a whole factor until it is
/// no wider than `limit` (compare.fit_factor).
pub fn load_capped(path: &Path, limit: usize) -> Result<(Vec<u8>, usize, usize), String> {
    let (buf, w, h) = bgra(path)?;
    let f = compare::fit_factor(w as i64, limit as i64).to_i64().unwrap_or(1).max(1) as usize;
    Ok(subsample(&buf, w, h, f))
}

/// compare.export_side_by_side: `a` and `b` next to each other in one PNG,
/// `a` on the left, each capped at `max_width` first. Where one is shorter
/// the rest of its column stays transparent, as Tk's blank photo did.
pub fn export_side_by_side(a: &Path, b: &Path, out: &Path, max_width: usize) -> Result<PathBuf, String> {
    let (ia, wa, ha) = load_capped(a, max_width)?;
    let (ib, wb, hb) = load_capped(b, max_width)?;
    let (cw, ch) = (wa + wb, ha.max(hb));
    let mut combined = vec![0u8; cw * ch * 4];
    for (x0, img, w, h) in [(0, &ia, wa, ha), (wa, &ib, wb, hb)] {
        for y in 0..h {
            let dst = (y * cw + x0) * 4;
            combined[dst..dst + w * 4].copy_from_slice(&img[y * w * 4..(y + 1) * w * 4]);
        }
    }
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    write_png(out, &mut combined, cw, ch)?;
    Ok(out.to_path_buf())
}

/// BGRA rows into a PNG file (GDI+'s PNG encoder).
fn write_png(out: &Path, bgra: &mut [u8], w: usize, h: usize) -> Result<(), String> {
    if !gdip() {
        return Err("gdiplus.dll is not available".into());
    }
    let fname = wide(out);
    unsafe {
        let mut bmp: *mut gp::GpBitmap = std::ptr::null_mut();
        if gp::GdipCreateBitmapFromScan0(w as i32, h as i32, (w * 4) as i32, ARGB32, bgra.as_mut_ptr(), &mut bmp) != 0 || bmp.is_null() {
            return Err(format!("couldn't make a {w}x{h} picture"));
        }
        let r = gp::GdipSaveImageToFile(bmp as *mut gp::GpImage, fname.as_ptr(), &PNG_ENCODER, std::ptr::null());
        gp::GdipDisposeImage(bmp as *mut gp::GpImage);
        if r != 0 {
            return Err(format!("couldn't open \"{}\": permission denied or no room (GDI+ status {r})", out.display()));
        }
    }
    Ok(())
}

// ================================================================ for the checks

/// For the real-event checks (drive.rs "compare.fixture"): a game folder
/// under LOCALAPPDATA (ui-pages points it at its scratch folder) with
/// `which` = "pair" (two PNGs 30 s apart), "one" (a single PNG) or "jpg"
/// (a pair whose newer shot is a JPG), then the card opened on it through
/// UiCmd::OpenCompare, as View::open_compare does.
pub fn open_fixture(rt: &Rt, which: &str) {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let dir = base.join(format!("compare-fixture-{which}"));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let shots: &[(&str, u8)] = match which {
        "one" => &[("Check Game 2026-11-28 10-00-00.png", 60)],
        "jpg" => &[("Check Game 2026-11-28 10-00-00.png", 60), ("Check Game 2026-11-28 10-00-30.jpg", 200)],
        _ => &[("Check Game 2026-11-28 10-00-00.png", 60), ("Check Game 2026-11-28 10-00-30.png", 200)],
    };
    for (name, v) in shots {
        let (w, h) = (320usize, 180usize);
        let mut buf = vec![*v; w * h * 4];
        for px in buf.chunks_exact_mut(4) {
            px[3] = 255;
        }
        let _ = write_png(&dir.join(name), &mut buf, w, h);
    }
    // the way GameControl.compare opens it (View::open_compare), so the app's routing is in the check too
    rt.sh.ui(crate::rt::UiCmd::OpenCompare(dir.to_string_lossy().into_owned(), "Check Game".into()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subsample_is_tk_shaped() {
        // 5x3, values = index: factor 2 keeps columns 0,2,4 of rows 0,2
        let buf: Vec<u8> = (0..15u8).flat_map(|i| [i, 0, 0, 255]).collect();
        let (s, w, h) = subsample(&buf, 5, 3, 2);
        assert_eq!((w, h), (3, 2));
        let firsts: Vec<u8> = s.chunks(4).map(|p| p[0]).collect();
        assert_eq!(firsts, vec![0, 2, 4, 10, 12, 14]);
    }

    #[test]
    fn export_round_trip() {
        let dir = std::env::temp_dir().join(format!("dlss5-compareui-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let (a, b, out) = (dir.join("a.png"), dir.join("b.png"), dir.join("sub").join("out.png"));
        for (p, w, h, v) in [(&a, 30usize, 20usize, 200u8), (&b, 10, 40, 50)] {
            let mut buf = vec![v; w * h * 4];
            for px in buf.chunks_exact_mut(4) {
                px[3] = 255;
            }
            write_png(p, &mut buf, w, h).unwrap();
        }
        export_side_by_side(&a, &b, &out, 20).unwrap();
        let (buf, w, h) = bgra(&out).unwrap();
        // a is 30 wide, capped at 20 -> factor 2 -> 15x10; b stays 10x40
        assert_eq!((w, h), (25, 40));
        assert_eq!(&buf[0..4], &[200, 200, 200, 255]);
        assert_eq!(&buf[(15) * 4..(15) * 4 + 4], &[50, 50, 50, 255]);
        assert_eq!(buf[(20 * 25) * 4 + 3], 0); // under a: transparent
        let jpg = dir.join("x.png");
        std::fs::write(&jpg, b"\xff\xd8\xff\xe0 not a png").unwrap();
        assert!(bgra(&jpg).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
