//! The Tk window's type, in egui: the same font files, the same pixel sizes,
//! the same advance and line height.
//!
//! theme.py asks for ("Cascadia Mono", "Consolas", "Courier New") and
//! ("Segoe Fluent Icons", "Segoe MDL2 Assets", "Segoe UI Symbol") and Tk takes
//! the first one installed. The same files are read here from the Windows
//! font folders (system, then the per-user one) - nothing is embedded, the
//! Microsoft fonts may not be redistributed and every Windows 10/11 has them.
//!
//! GDI, which draws Tk's text, rounds every advance to whole pixels and
//! spaces lines by the font's Windows ascent + descent. egui keeps fractional
//! advances and uses the hhea metrics, so Cascadia came out 5% narrower and
//! lines 2 px shorter. Each run of text here carries the difference as
//! letter spacing and an explicit line height, so a label measures what it
//! measured in Tk and a button sized for its label still fits it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use eframe::egui::{
    self, text::LayoutJob, Align2, Color32, Context, FontData, FontDefinitions, FontFamily, FontId,
    Galley, Pos2, Rect, TextFormat, Vec2,
};
use eframe::epaint::text::{FontTweak, VariationCoords};

use crate::theme::{self, Font};

/// The numbers GDI uses, read from the font file.
#[derive(Clone, Copy, Debug, Default)]
pub struct Metrics {
    pub upem: f32,
    pub win_asc: f32,
    pub win_desc: f32,
    pub adv: f32,
}

fn be16(d: &[u8], o: usize) -> Option<u16> {
    d.get(o..o + 2).map(|b| u16::from_be_bytes([b[0], b[1]]))
}
fn be32(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// head.unitsPerEm, OS/2 usWinAscent/usWinDescent, the first hmtx advance
/// (a monospaced font's every advance). A .ttc is read at its first face.
pub fn metrics_of(data: &[u8]) -> Option<Metrics> {
    let mut base = 0usize;
    if data.get(0..4) == Some(b"ttcf") {
        base = be32(data, 12)? as usize;
    }
    let n = be16(data, base + 4)? as usize;
    let mut tables: HashMap<&[u8], usize> = HashMap::new();
    for i in 0..n {
        let rec = base + 12 + 16 * i;
        let tag = data.get(rec..rec + 4)?;
        tables.insert(tag, be32(data, rec + 8)? as usize);
    }
    let head = *tables.get(&b"head"[..])?;
    let os2 = *tables.get(&b"OS/2"[..])?;
    let hmtx = *tables.get(&b"hmtx"[..])?;
    Some(Metrics {
        upem: be16(data, head + 18)? as f32,
        win_asc: be16(data, os2 + 74)? as f32,
        win_desc: be16(data, os2 + 76)? as f32,
        adv: be16(data, hmtx)? as f32,
    })
}

struct Face {
    file: &'static str,
    bold_file: Option<&'static str>,
    /// a variable font whose bold is its wght axis at 700
    variable_bold: bool,
}

fn mono_faces() -> [(&'static str, Face); 3] {
    [
        ("Cascadia Mono", Face { file: "CascadiaMono.ttf", bold_file: None, variable_bold: true }),
        ("Consolas", Face { file: "consola.ttf", bold_file: Some("consolab.ttf"), variable_bold: false }),
        ("Courier New", Face { file: "cour.ttf", bold_file: Some("courbd.ttf"), variable_bold: false }),
    ]
}

fn icon_faces() -> [(&'static str, &'static str); 3] {
    [
        ("Segoe Fluent Icons", "SegoeIcons.ttf"),
        ("Segoe MDL2 Assets", "segmdl2.ttf"),
        ("Segoe UI Symbol", "seguisym.ttf"),
    ]
}

fn font_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let windir = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    out.push(windir.join("Fonts"));
    if let Some(l) = std::env::var_os("LOCALAPPDATA") {
        out.push(PathBuf::from(l).join("Microsoft").join("Windows").join("Fonts"));
    }
    out
}

fn read_font(name: &str) -> Option<Vec<u8>> {
    font_dirs().into_iter().find_map(|d| std::fs::read(d.join(name)).ok())
}

/// What was found: the family names (as theme.py's _first_available would
/// answer) and their metrics.
#[derive(Clone, Debug)]
pub struct Loaded {
    pub mono_family: String,
    pub icon_family: String,
    pub mono: Metrics,
    pub icons: Metrics,
}

static LOADED: OnceLock<Loaded> = OnceLock::new();

pub fn loaded() -> Option<&'static Loaded> {
    LOADED.get()
}

pub const MONO: &str = "mono";
pub const MONO_BOLD: &str = "mono_bold";
pub const ICONS: &str = "icons";

/// Install the window's fonts on this context. Call once, before the first frame.
pub fn install(ctx: &Context) -> Loaded {
    let mut defs = FontDefinitions::empty();
    let mut mono_name = String::new();
    let mut mono_m = Metrics::default();
    let mut mono_list: Vec<String> = Vec::new();
    let mut bold_list: Vec<String> = Vec::new();
    for (family, face) in mono_faces() {
        let Some(data) = read_font(face.file) else { continue };
        let Some(m) = metrics_of(&data) else { continue };
        let data = Arc::new(data);
        defs.font_data.insert(family.to_string(), Arc::new(FontData::from_blob(data.clone(), 0)));
        mono_list.push(family.to_string());
        let bold_key = format!("{family} bold");
        if face.variable_bold {
            let mut fd = FontData::from_blob(data, 0);
            fd.tweak = FontTweak { coords: VariationCoords::new([(b"wght", 700.0)]), ..Default::default() };
            defs.font_data.insert(bold_key.clone(), Arc::new(fd));
            bold_list.push(bold_key);
        } else if let Some(bd) = face.bold_file.and_then(read_font) {
            defs.font_data.insert(bold_key.clone(), Arc::new(FontData::from_owned(bd)));
            bold_list.push(bold_key);
        } else {
            bold_list.push(family.to_string());
        }
        if mono_name.is_empty() {
            mono_name = family.to_string();
            mono_m = m;
        }
    }
    let mut icon_name = String::new();
    let mut icon_m = Metrics::default();
    let mut icon_list: Vec<String> = Vec::new();
    for (family, file) in icon_faces() {
        let Some(data) = read_font(file) else { continue };
        let Some(m) = metrics_of(&data) else { continue };
        defs.font_data.insert(family.to_string(), Arc::new(FontData::from_owned(data)));
        icon_list.push(family.to_string());
        if icon_name.is_empty() {
            icon_name = family.to_string();
            icon_m = m;
        }
    }
    // Letters the mono font lacks (a game called by its Japanese name, an
    // arrow) come from Segoe UI and its symbol font, as Windows' own font
    // linking gives them to Tk.
    let mut extra: Vec<String> = Vec::new();
    for (key, file) in [("Segoe UI", "segoeui.ttf"), ("Segoe UI Symbol", "seguisym.ttf")] {
        if !defs.font_data.contains_key(key) {
            if let Some(d) = read_font(file) {
                defs.font_data.insert(key.to_string(), Arc::new(FontData::from_owned(d)));
            }
        }
        if defs.font_data.contains_key(key) {
            extra.push(key.to_string());
        }
    }
    let with = |mut v: Vec<String>, more: &[String]| {
        for m in more {
            if !v.contains(m) {
                v.push(m.clone());
            }
        }
        v
    };
    defs.families.insert(FontFamily::Name(MONO.into()), with(mono_list.clone(), &extra));
    defs.families.insert(FontFamily::Name(MONO_BOLD.into()), with(bold_list, &with(mono_list.clone(), &extra)));
    defs.families.insert(FontFamily::Name(ICONS.into()), with(icon_list, &extra));
    // egui's own widgets (the text box) use these two
    defs.families.insert(FontFamily::Monospace, with(mono_list.clone(), &extra));
    defs.families.insert(FontFamily::Proportional, with(mono_list, &extra));
    ctx.set_fonts(defs.clone());
    *DEFS.lock().unwrap_or_else(|e| e.into_inner()) = Some(defs);
    CJK.store(false, Ordering::Relaxed);
    let l = Loaded { mono_family: mono_name, icon_family: icon_name, mono: mono_m, icons: icon_m };
    let _ = LOADED.set(l.clone());
    l
}

static DEFS: Mutex<Option<FontDefinitions>> = Mutex::new(None);
static CJK: AtomicBool = AtomicBool::new(false);

/// Chinese, Japanese and Korean letters: Segoe UI has none, Windows' font
/// linking gives them to Tk from these. Tens of MB each, so they are read
/// only once a text that needs them is drawn (a game by its Japanese name).
/// (family, regular file, bold file): a bold label draws its CJK letters
/// from the bold face, as GDI's font linking does for Tk.
const CJK_FACES: [(&str, &str, &str); 3] = [
    ("Yu Gothic", "YuGothM.ttc", "YuGothB.ttc"),
    ("Microsoft YaHei", "msyh.ttc", "msyhbd.ttc"),
    ("Malgun Gothic", "malgun.ttf", "malgunbd.ttf"),
];

/// CJK_FACES in the order they are tried. A Chinese window draws its
/// Han letters from Microsoft YaHei: Yu Gothic first gave them Japanese
/// shapes. Everyone else keeps Yu Gothic first (a game's Japanese name).
pub fn cjk_faces(lang: &str) -> Vec<(&'static str, &'static str, &'static str)> {
    let mut v = CJK_FACES.to_vec();
    if lang == "zh-CN" {
        v.sort_by_key(|f| f.0 != "Microsoft YaHei");
    }
    v
}

/// The window's language changed: put the CJK fallbacks (when they are
/// loaded already) in that language's order. Nothing is read from disk.
pub fn relang(ctx: &Context) {
    if !CJK.load(Ordering::Relaxed) {
        return;
    }
    let mut g = DEFS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(defs) = g.as_mut() else { return };
    let order: Vec<String> = cjk_faces(&dlss5_i18n::current()).iter().map(|f| f.0.to_string()).collect();
    let rank = |k: &String| -> Option<usize> {
        let base = k.strip_suffix(" bold").unwrap_or(k.as_str());
        order.iter().position(|o| o == base)
    };
    for list in defs.families.values_mut() {
        // the CJK keys keep their slots at the end; only their order changes
        let mut cjk: Vec<String> = list.iter().filter(|k| rank(k).is_some()).cloned().collect();
        if cjk.is_empty() {
            continue;
        }
        list.retain(|k| rank(k).is_none());
        cjk.sort_by_key(|k| rank(k).unwrap_or(usize::MAX));
        list.extend(cjk);
    }
    ctx.set_fonts(defs.clone());
    ctx.request_repaint();
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x11FF | 0x2E80..=0x2FDF | 0x3000..=0x30FF | 0x3130..=0x318F | 0x3190..=0x9FFF
        | 0xA960..=0xA97F | 0xAC00..=0xD7FF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFFEF
        | 0x20000..=0x3FFFF)
}

/// A CJK face, sat on the mono face's baseline. egui places a fallback
/// face's glyphs by that face's own ascent, and Yu Gothic's tall one drew
/// its letters a third of a line above the Latin ones beside them (the
/// language list "English, <zh name>": the YaHei letter low, the Yu Gothic
/// ones high).
fn cjk_data(key: &str, d: Vec<u8>) -> FontData {
    let mut f = FontData::from_owned(d);
    if key == "Yu Gothic" {
        f.tweak = FontTweak { y_offset_factor: YU_GOTHIC_DROP, ..Default::default() };
    }
    f
}

/// How far Yu Gothic is moved down, as a fraction of the font size.
pub const YU_GOTHIC_DROP: f32 = 0.3;

/// Add the CJK fallbacks the first time `text` needs them. The new fonts
/// draw from the next frame on.
pub fn ensure_cjk(ctx: &Context, text: &str) {
    if CJK.load(Ordering::Relaxed) || text.is_ascii() || !text.chars().any(is_cjk) {
        return;
    }
    CJK.store(true, Ordering::Relaxed);
    let mut g = DEFS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(defs) = g.as_mut() else { return };
    // (regular key, bold key or the regular one when the bold file is missing)
    let mut added: Vec<(String, String)> = vec![];
    for (key, file, bold_file) in cjk_faces(&dlss5_i18n::current()) {
        if let Some(d) = read_font(file) {
            defs.font_data.insert(key.to_string(), Arc::new(cjk_data(key, d)));
            let bold_key = format!("{key} bold");
            let bold = match read_font(bold_file) {
                Some(b) => {
                    defs.font_data.insert(bold_key.clone(), Arc::new(cjk_data(key, b)));
                    bold_key
                }
                None => key.to_string(),
            };
            added.push((key.to_string(), bold));
        }
    }
    if added.is_empty() {
        return;
    }
    for (fam, list) in defs.families.iter_mut() {
        let bold = matches!(fam, FontFamily::Name(n) if &**n == MONO_BOLD);
        for (regular, b) in &added {
            let a = if bold { b } else { regular };
            if !list.contains(a) {
                list.push(a.clone());
            }
        }
    }
    ctx.set_fonts(defs.clone());
    ctx.request_repaint();
}

thread_local! {
    static CTX: RefCell<Option<Context>> = const { RefCell::new(None) };
}

/// The context `width()` measures with; the shell sets it every frame.
pub fn set_context(ctx: &Context) {
    CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
}

pub fn context() -> Option<Context> {
    CTX.with(|c| c.borrow().clone())
}

/// Tk's pixel numbers for one font request.
#[derive(Clone, Copy, Debug)]
pub struct Px {
    pub em: f32,
    pub adv: f32,
    pub ascent: f32,
    pub linespace: f32,
}

pub fn tk_px(font: Font) -> Px {
    let em = font.em_px();
    let m = loaded().map(|l| if font.icons { l.icons } else { l.mono }).unwrap_or(Metrics {
        upem: 2048.0,
        win_asc: 2226.0,
        win_desc: 480.0,
        adv: 1200.0,
    });
    let r = |v: f32| (em * v / m.upem).round();
    let ascent = r(m.win_asc);
    Px { em, adv: r(m.adv), ascent, linespace: ascent + r(m.win_desc) }
}

pub fn family(font: Font) -> FontFamily {
    FontFamily::Name(if font.icons { ICONS } else if font.bold { MONO_BOLD } else { MONO }.into())
}

pub fn font_id(font: Font) -> FontId {
    FontId::new(font.em_px(), family(font))
}

fn format(ctx: &Context, font: Font, color: Color32, wrapped: bool) -> TextFormat {
    let p = tk_px(font);
    let id = font_id(font);
    let spacing = if font.icons {
        0.0
    } else {
        let egui_adv = ctx.fonts_mut(|f| f.glyph_width(&id, 'M'));
        p.adv - egui_adv
    };
    TextFormat {
        font_id: id,
        color,
        extra_letter_spacing: spacing,
        line_height: if wrapped || !font.icons { Some(p.linespace) } else { None },
        ..Default::default()
    }
}

/// The laid-out text. `wrap` is Tk's `width=`: break at words to fit.
pub fn galley(ctx: &Context, text: &str, font: Font, color: Color32, wrap: Option<f32>) -> Arc<Galley> {
    ensure_cjk(ctx, text);
    let mut job = LayoutJob::single_section(text.to_string(), format(ctx, font, color, wrap.is_some()));
    if let Some(w) = wrap {
        job.wrap.max_width = w.max(1.0);
    }
    ctx.fonts_mut(|f| f.layout_job(job))
}

/// The y of the first line's baseline inside a galley.
pub fn baseline_in(g: &Galley) -> f32 {
    for row in &g.rows {
        if let Some(gl) = row.row.glyphs.first() {
            return row.pos.y + gl.pos.y;
        }
    }
    g.rows.first().map(|r| r.pos.y).unwrap_or(0.0)
}

/// Width in pixels, as Tk's font.measure answers.
pub fn width(text: &str, font: Font) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    match context() {
        Some(ctx) => {
            let g = galley(&ctx, text, font, Color32::WHITE, None);
            g.size().x.round()
        }
        None => text.chars().count() as f32 * tk_px(font).adv,
    }
}

/// Where Tk puts text anchored at (x, y): the box of its lines (width of the
/// text, linespace per line) placed by the anchor. Returns the galley's
/// paint position and the Tk bbox.
pub fn place(g: &Galley, font: Font, x: f32, y: f32, anchor: Align2) -> (Pos2, Rect) {
    let p = tk_px(font);
    let lines = g.rows.iter().filter(|r| !r.row.glyphs.is_empty() || g.rows.len() == 1).count().max(1);
    let size = Vec2::new(g.size().x.round(), p.linespace * lines as f32);
    // Tk places the box by whole pixels: the centre anchors take half the
    // size rounded down (x - w/2 in integer arithmetic)
    let (x, y) = (x.round(), y.round());
    let left = match anchor.x() {
        egui::Align::Min => x,
        egui::Align::Center => x - (size.x / 2.0).floor(),
        egui::Align::Max => x - size.x,
    };
    let top = match anchor.y() {
        egui::Align::Min => y,
        egui::Align::Center => y - (size.y / 2.0).floor(),
        egui::Align::Max => y - size.y,
    };
    let rect = Rect::from_min_size(Pos2::new(left, top), size);
    let baseline = rect.min.y + p.ascent;
    let pos = Pos2::new(rect.min.x, baseline - baseline_in(g));
    (pos, rect)
}

/// The glyph's text: a theme glyph name, or the text itself.
pub fn glyph_text(name: &str) -> String {
    theme::glyph(name)
}

pub fn egui_align(anchor: &str) -> Align2 {
    match anchor {
        "w" => Align2::LEFT_CENTER,
        "e" => Align2::RIGHT_CENTER,
        "n" => Align2::CENTER_TOP,
        "s" => Align2::CENTER_BOTTOM,
        "nw" => Align2::LEFT_TOP,
        "ne" => Align2::RIGHT_TOP,
        "sw" => Align2::LEFT_BOTTOM,
        "se" => Align2::RIGHT_BOTTOM,
        _ => Align2::CENTER_CENTER,
    }
}

