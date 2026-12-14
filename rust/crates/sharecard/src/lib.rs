//! core/sharecard.py: the share card, one PNG per game in
//! <Pictures>\DLSS5-Autopilot\<exe stem>-card-<UTC yyyymmddThhmmssZ>.png.
//! Nothing is uploaded; sharing it is the person's to do. Anything missing
//! is said on the card in its place, with the button that makes it.
//!
//! plan() is pure and compared whole by rust_diff; render() draws a plan
//! with the image crate and glyphs.rs (two font engines never agree to the
//! pixel, so the diff checks the file, not the pixels); make() finds the
//! pictures, plans, renders and returns the path.
#![allow(clippy::result_large_err)]

pub mod glyphs;

use std::collections::HashMap;
use std::sync::OnceLock;

use dlss5_core::py::json::{Dict, J};
use dlss5_core::py::path as pp;
use dlss5_core::py::err::PyErr;
use image::{ImageFormat, ImageReader, RgbImage};
use regex::Regex;

pub const FOLDER: &str = "DLSS5-Autopilot";
pub const W: i64 = 1600;
pub const H: i64 = 900;
pub const BG: [u8; 3] = [11, 12, 14];
pub const PANEL: [u8; 3] = [24, 26, 31];
pub const TEXT: [u8; 3] = [236, 233, 226];
pub const MUTED: [u8; 3] = [150, 156, 165];
pub const AMBER: [u8; 3] = [230, 172, 80];
const TITLE_MAX: usize = 52;
const LINE_MAX: usize = 90;
pub const SHOT_BOX: [i64; 4] = [48, 148, 1024, 640];
pub const CLIP_BOX: [i64; 4] = [1112, 500, 440, 248];
const COL: i64 = 1112;
// Windows first, then the Linux families a Deck or a desktop ships
pub const FONT_REGULAR: [&str; 6] = [
    "segoeui.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
];
pub const FONT_BOLD: [&str; 6] = [
    "segoeuib.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/noto/NotoSans-Bold.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
];
pub const NO_SHOT: [&str; 2] =
    ["no on/off screenshot", "in the game, press Home, open the DLSS 5 Autopilot tab and press 'on/off screenshot'."];
pub const NO_BENCH: [&str; 3] = ["no benchmark", "press 'benchmark 60 s' on the game's page", "with the game running and DLSS 5 on."];
pub const NO_FONT: &str = "No font to write the card with (looked for Segoe UI, DejaVu Sans and Noto Sans).";
pub const NO_NAME: &str = "Nine cards were already made this second - wait a second and try again.";

fn no_write(folder: &str) -> String {
    format!("Could not save the card in {folder}.")
}

fn card_err(msg: impl Into<String>) -> PyErr {
    PyErr::new("CardError", msg)
}

fn lower(v: &str) -> String {
    v.chars().map(|c| c.to_ascii_lowercase()).collect()
}

/// clip.safe_name: the name clip.py gives a game's clips.
pub fn safe_name(name: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"[^A-Za-z0-9._-]+").unwrap());
    let cut = |s: &str| s.trim_matches(['.', '_', ' ']).to_string();
    let first = cut(&re.replace_all(name, "_"));
    let s = cut(&first.chars().take(60).collect::<String>());
    if s.is_empty() {
        "clip".into()
    } else {
        s
    }
}

/// %USERPROFILE%\<kind>\DLSS5-Autopilot (HOME, then the home folder,
/// where USERPROFILE is unset).
pub fn place(kind: &str, env: Option<&HashMap<String, String>>) -> String {
    let get = |k: &str| match env {
        Some(e) => e.get(k).cloned(),
        None => std::env::var(k).ok(),
    };
    let home = get("USERPROFILE")
        .filter(|v| !v.is_empty())
        .or_else(|| get("HOME").filter(|v| !v.is_empty()))
        .unwrap_or_else(|| std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default());
    pp::pjoin(&pp::pjoin(&pp::pathlib_str(&home), kind), FOLDER)
}

fn shot_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(.+)-([0-9]{8})[Tt]([0-9]{6})[Zz](?:-([2-9]))?\.[Pp][Nn][Gg]$").unwrap())
}

fn clip_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(.+)-([0-9]{8})-([0-9]{6})[Zz]\.[Mm][Pp]4$").unwrap())
}

fn names(folder: &str) -> Option<Vec<String>> {
    let rd = std::fs::read_dir(folder).ok()?;
    Some(rd.filter_map(|e| e.ok()).filter_map(|e| e.file_name().into_string().ok()).collect())
}

/// The newest probe screenshot of this game in `folder`, by the name's own
/// UTC stamp, then its -2..-9.
pub fn find_shot(folder: &str, exe_stem: &str) -> Option<String> {
    let want = lower(exe_stem);
    if want.is_empty() {
        return None;
    }
    let mut best: Option<(String, String, String, String)> = None;
    for n in names(folder)? {
        let Some(m) = shot_re().captures(&n) else { continue };
        if lower(&m[1]) != want {
            continue;
        }
        let k = (m[2].to_string(), m[3].to_string(), m.get(4).map(|x| x.as_str()).unwrap_or("1").to_string(), n.clone());
        if best.as_ref().is_none_or(|b| k > *b) {
            best = Some(k);
        }
    }
    best.map(|b| pp::pjoin(&pp::pathlib_str(folder), &b.3))
}

/// The newest clip.py clip of this game in `folder`.
pub fn find_clip(folder: &str, exe_stem: &str) -> Option<String> {
    let want = lower(&safe_name(exe_stem));
    let mut best: Option<(String, String, String)> = None;
    for n in names(folder)? {
        let Some(m) = clip_re().captures(&n) else { continue };
        if lower(&m[1]) != want {
            continue;
        }
        let k = (m[2].to_string(), m[3].to_string(), n.clone());
        if best.as_ref().is_none_or(|b| k > *b) {
            best = Some(k);
        }
    }
    best.map(|b| pp::pjoin(&pp::pathlib_str(folder), &b.2))
}

fn gm(now: i64, fmt: &str) -> Result<String, PyErr> {
    if !(0..32503680000).contains(&now) {
        return Err(PyErr::new("ValueError", "time out of range"));
    }
    let t = chrono::DateTime::from_timestamp(now, 0).ok_or_else(|| PyErr::new("ValueError", "time out of range"))?;
    Ok(t.format(fmt).to_string())
}

pub fn stamp(now: i64) -> Result<String, PyErr> {
    gm(now, "%Y%m%dT%H%M%SZ")
}

/// The first free <stem>-card-<stamp>.png, then -2 .. -9.
pub fn out_path(folder: &str, exe_stem: &str, now: i64) -> Result<String, PyErr> {
    let base = format!("{}-card-{}", safe_name(exe_stem), stamp(now)?);
    for nth in ["", "-2", "-3", "-4", "-5", "-6", "-7", "-8", "-9"] {
        let p = pp::pjoin(&pp::pathlib_str(folder), &format!("{base}{nth}.png"));
        if !std::path::Path::new(&p).exists() {
            return Ok(p);
        }
    }
    Err(card_err(NO_NAME))
}

/// [x, y, w, h]: a picture iw x ih inside `bx` (x, y, w, h), whole and
/// centred, in integer arithmetic.
pub fn fit(iw: i64, ih: i64, bx: [i64; 4]) -> [i64; 4] {
    let [x, y, bw, bh] = bx;
    let (w, h) = if iw * bh >= ih * bw { (bw, (ih * bw).div_euclid(iw).max(1)) } else { ((iw * bh).div_euclid(ih).max(1), bh) };
    [x + (bw - w).div_euclid(2), y + (bh - h).div_euclid(2), w, h]
}

fn cut(s: &str, n: usize) -> String {
    let words: Vec<&str> = s.split(dlss5_core::py::isspace).filter(|w| !w.is_empty()).collect();
    let s = words.join(" ");
    if s.chars().count() <= n {
        return s;
    }
    let head: String = s.chars().take(n - 3).collect();
    format!("{}...", head.trim_end_matches(dlss5_core::py::isspace))
}

/// One line of at most n characters, or two: the words that fit, then the
/// rest (cut at n). A first word longer than n is cut on its own.
fn wrap(s: &str, n: usize) -> Vec<String> {
    let words: Vec<&str> = s.split(dlss5_core::py::isspace).filter(|w| !w.is_empty()).collect();
    let mut first = String::new();
    let mut i = 0;
    while i < words.len() {
        let next = if first.is_empty() { words[i].to_string() } else { format!("{first} {}", words[i]) };
        if next.chars().count() > n {
            break;
        }
        first = next;
        i += 1;
    }
    if first.is_empty() {
        return vec![cut(s, n)];
    }
    let rest = words[i..].join(" ");
    let mut out = vec![first];
    if !rest.is_empty() {
        out.push(cut(&rest, n));
    }
    out
}

fn js(v: &str) -> J {
    J::s(v)
}

fn int(v: i64) -> J {
    J::Int(dlss5_core::py::int::PyInt::from_i64(v))
}

fn color(c: [u8; 3]) -> J {
    J::List(c.iter().map(|v| int(*v as i64)).collect())
}

fn obj(pairs: Vec<(&str, J)>) -> J {
    let mut d = Dict::new();
    for (k, v) in pairs {
        d.set(js(k), v);
    }
    J::Dict(d)
}

fn t(x: i64, y: i64, size: i64, bold: bool, c: [u8; 3], text: &str) -> J {
    obj(vec![("x", int(x)), ("y", int(y)), ("size", int(size)), ("bold", J::Bool(bold)), ("color", color(c)), ("text", js(text))])
}

fn rect(b: [i64; 4]) -> J {
    obj(vec![("x", int(b[0])), ("y", int(b[1])), ("w", int(b[2])), ("h", int(b[3])), ("color", color(PANEL))])
}

/// A picture that was read whole: its path and size.
#[derive(Clone, Debug)]
pub struct Pic {
    pub path: String,
    pub w: i64,
    pub h: i64,
}

fn slot(name: &str, p: &Pic, b: [i64; 4]) -> J {
    let [x, y, w, h] = fit(p.w, p.h, b);
    obj(vec![("slot", js(name)), ("path", js(&p.path)), ("x", int(x)), ("y", int(y)), ("w", int(w)), ("h", int(h))])
}

/// Everything the card draws, as the Python twin's dict. `bench` is
/// benchmark::parse()'s result, or None.
#[allow(clippy::too_many_arguments)]
pub fn plan(game: &str, exe_stem: &str, gpu: &str, driver: &str, route: &str, bench: Option<&J>, shot: Option<&Pic>, clip: Option<&Pic>, _version: &str, now: i64) -> Result<J, PyErr> {
    let (mut texts, mut rects, mut images, mut missing) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let title = if !game.is_empty() {
        game
    } else if !exe_stem.is_empty() {
        exe_stem
    } else {
        "?"
    };
    texts.push(t(48, 40, 40, true, TEXT, &cut(title, TITLE_MAX)));
    let g = cut(gpu, 40);
    let sub = [
        if g.is_empty() { "graphics card unknown".to_string() } else { g },
        if driver.is_empty() { "driver unknown".to_string() } else { format!("driver {}", cut(driver, 20)) },
        if route.is_empty() { "route unknown".to_string() } else { format!("route: {}", cut(&dlss5_dlss::community::route_name(route), 40)) },
    ]
    .join(" | ");
    texts.push(t(48, 96, 22, false, MUTED, &sub));
    rects.push(rect(SHOT_BOX));
    match shot {
        Some(p) => images.push(slot("shot", p, SHOT_BOX)),
        None => {
            missing.push(js("screenshot"));
            texts.push(t(80, 420, 28, true, TEXT, NO_SHOT[0]));
            texts.push(t(80, 464, 20, false, MUTED, NO_SHOT[1]));
        }
    }
    texts.push(t(COL, 148, 20, true, AMBER, "benchmark"));
    let sm = bench.filter(|b| b.truthy()).and_then(|b| dlss5_benchmark::summary(Some(b)));
    let fl = |x: f64| dlss5_core::py::json::py_str(&J::Float(x));
    match sm {
        Some(s) => {
            let low = |v: Option<f64>| v.map(|x| format!(", 1% low {}", fl(x))).unwrap_or_default();
            texts.push(t(COL, 184, 64, true, TEXT, &format!("{} fps", fl(s.on_fps))));
            texts.push(t(COL, 266, 22, false, MUTED, &format!("with DLSS 5 on{}", low(s.on_low_fps))));
            texts.push(t(COL, 308, 44, true, TEXT, &format!("{} fps", fl(s.off_fps))));
            texts.push(t(COL, 366, 22, false, MUTED, &format!("with DLSS 5 off{}", low(s.off_low_fps))));
            // the cost line, or "No cost measured: ..." over two lines
            let mut y = 410;
            for part in wrap(&s.lines[2], 44) {
                texts.push(t(COL, y, 22, false, AMBER, &part));
                y += 30;
            }
            if s.lines.len() > 3 {
                texts.push(t(COL, y + 4, 20, false, MUTED, &cut(&s.lines[3], 44)));
            }
        }
        None => {
            missing.push(js("benchmark"));
            texts.push(t(COL, 184, 28, true, TEXT, NO_BENCH[0]));
            texts.push(t(COL, 228, 20, false, MUTED, NO_BENCH[1]));
            texts.push(t(COL, 256, 20, false, MUTED, NO_BENCH[2]));
        }
    }
    if let Some(p) = clip {
        rects.push(rect(CLIP_BOX));
        images.push(slot("clip", p, CLIP_BOX));
        texts.push(t(COL, CLIP_BOX[1] + CLIP_BOX[3] + 8, 18, false, MUTED, "a frame from the clip"));
    }
    stamp(now)?;
    let when = gm(now, "%Y-%m-%d %H:%M")?;
    texts.push(t(48, 830, 18, false, MUTED, &cut(&if when.is_empty() { String::new() } else { format!("{when} UTC") }, LINE_MAX)));
    Ok(obj(vec![
        ("w", int(W)),
        ("h", int(H)),
        ("bg", color(BG)),
        ("rects", J::List(rects)),
        ("images", J::List(images)),
        ("texts", J::List(texts)),
        ("missing", J::List(missing)),
    ]))
}

/// The font this card writes with, or None.
pub fn font_file(bold: bool, windir: Option<&str>) -> Option<String> {
    let wd = match windir {
        Some(w) => w.to_string(),
        None => std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()),
    };
    for f in if bold { FONT_BOLD } else { FONT_REGULAR } {
        let p = if f.starts_with('/') { f.to_string() } else { pp::pjoin(&pp::pjoin(&pp::pathlib_str(&wd), "Fonts"), f) };
        if std::path::Path::new(&p).is_file() {
            return Some(p);
        }
    }
    None
}

/// A PNG read whole, as RGB, or None when it cannot be.
pub fn load(path: &str) -> Option<RgbImage> {
    if path.is_empty() {
        return None;
    }
    let r = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    if r.format() != Some(ImageFormat::Png) {
        return None;
    }
    Some(r.decode().ok()?.to_rgb8())
}

fn jget<'a>(v: &'a J, k: &str) -> Option<&'a J> {
    match v {
        J::Dict(d) => d.get_str(k),
        _ => None,
    }
}

fn ji(v: &J, k: &str) -> i64 {
    match jget(v, k) {
        Some(J::Int(i)) => i.to_i64().unwrap_or(0),
        _ => 0,
    }
}

fn jc(v: &J, k: &str) -> [u8; 3] {
    match jget(v, k) {
        Some(J::List(l)) if l.len() == 3 => {
            let c = |x: &J| match x {
                J::Int(i) => i.to_i64().unwrap_or(0).clamp(0, 255) as u8,
                _ => 0,
            };
            [c(&l[0]), c(&l[1]), c(&l[2])]
        }
        _ => [0, 0, 0],
    }
}

fn list<'a>(v: &'a J, k: &str) -> &'a [J] {
    match jget(v, k) {
        Some(J::List(l)) => l,
        _ => &[],
    }
}

/// Draw plan `p` into `out` (PNG, written beside it and moved over).
/// `pictures` maps a slot's path to the picture load() already read.
pub fn render(p: &J, out: &str, pictures: &HashMap<String, RgbImage>) -> Result<(), PyErr> {
    let (Some(reg), Some(bold)) = (font_file(false, None), font_file(true, None)) else { return Err(card_err(NO_FONT)) };
    let faces = [std::fs::read(&reg).map_err(|_| card_err(NO_FONT))?, std::fs::read(&bold).map_err(|_| card_err(NO_FONT))?];
    let (w, h) = (ji(p, "w").max(1) as u32, ji(p, "h").max(1) as u32);
    let bg = jc(p, "bg");
    let mut img = RgbImage::from_pixel(w, h, image::Rgb(bg));
    for r in list(p, "rects") {
        let c = image::Rgb(jc(r, "color"));
        let (x0, y0) = (ji(r, "x").max(0) as u32, ji(r, "y").max(0) as u32);
        for y in y0..((ji(r, "y") + ji(r, "h")).max(0) as u32).min(h) {
            for x in x0..((ji(r, "x") + ji(r, "w")).max(0) as u32).min(w) {
                img.put_pixel(x, y, c);
            }
        }
    }
    for im in list(p, "images") {
        let path = match jget(im, "path") {
            Some(J::Str(s)) => s.clone(),
            _ => continue,
        };
        let loaded;
        let src = match pictures.get(&path) {
            Some(s) => s,
            None => match load(&path) {
                Some(s) => {
                    loaded = s;
                    &loaded
                }
                None => continue,
            },
        };
        let (iw, ih) = (ji(im, "w").max(1) as u32, ji(im, "h").max(1) as u32);
        let scaled = image::imageops::resize(src, iw, ih, image::imageops::FilterType::Lanczos3);
        image::imageops::replace(&mut img, &scaled, ji(im, "x"), ji(im, "y"));
    }
    for tx in list(p, "texts") {
        let text = match jget(tx, "text") {
            Some(J::Str(s)) => s.as_str(),
            _ => continue,
        };
        let b = matches!(jget(tx, "bold"), Some(J::Bool(true)));
        if !glyphs::draw(&mut img, &faces[b as usize], ji(tx, "size") as f32, ji(tx, "x") as i32, ji(tx, "y") as i32, jc(tx, "color"), text) {
            return Err(card_err(NO_FONT));
        }
    }
    let tmp = format!("{out}.tmp");
    let folder = pp::parent(&pp::pathlib_str(out));
    if img.save_with_format(&tmp, ImageFormat::Png).and_then(|_| std::fs::rename(&tmp, out).map_err(image::ImageError::IoError)).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return Err(card_err(no_write(&folder)));
    }
    Ok(())
}

/// clip.find_ffmpeg: the video player's tools\ffmpeg.exe (set up or
/// default folder), else PATH.
pub fn find_ffmpeg() -> Option<String> {
    let set = match dlss5_prefs::get(dlss5_video::PREF_KEY, J::Null) {
        Ok(J::Str(s)) if !s.is_empty() => Some(s),
        _ => None,
    };
    for d in set.into_iter().chain(std::iter::once(dlss5_video::default_dir())) {
        let p = pp::pjoin(&dlss5_video::tools_dir(&d), dlss5_video::FFMPEG);
        if std::path::Path::new(&p).is_file() {
            return Some(p);
        }
    }
    dlss5_core::py::subprocess::which("ffmpeg")
}

/// One frame of a clip as a PNG in the temp folder, through ffmpeg. None
/// when there is no ffmpeg or it fails. The clip starts with DLSS 5 on.
pub fn clip_still(mp4: &str, at: f64) -> Option<String> {
    let ff = find_ffmpeg()?;
    if mp4.is_empty() {
        return None;
    }
    let out = std::env::temp_dir().join(format!("dlss5-card-{}-{}.png", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
    let out = out.to_string_lossy().to_string();
    let args: Vec<String> = [ff.as_str(), "-v", "error", "-ss", &format!("{at}"), "-i", mp4, "-frames:v", "1", "-y", &out].iter().map(|s| s.to_string()).collect();
    let opts = dlss5_child::Opts { creationflags: 0x0800_0000, ..Default::default() };
    match dlss5_child::run(&args, &opts, None, true, Some(30.0), false) {
        Ok(r) if r.returncode == 0 && std::fs::metadata(&out).map(|m| m.len() > 0).unwrap_or(false) => Some(out),
        _ => {
            let _ = std::fs::remove_file(&out);
            None
        }
    }
}

/// What the clip frame is: the newest clip of this game (Auto), none, or a
/// PNG to use as the frame.
pub enum Clip {
    Auto,
    Off,
    Frame(String),
}

/// Make the card and return its path. `bench` is benchmark::read()'s
/// result or None. Err is a CardError with the sentence for the person.
#[allow(clippy::too_many_arguments)]
pub fn make(game: &str, exe: Option<&str>, route: &str, gpu_name: &str, driver: &str, bench: Option<&J>, version: &str, pictures: Option<&str>, videos: Option<&str>, clip: Clip, now: Option<i64>) -> Result<String, PyErr> {
    if font_file(false, None).is_none() || font_file(true, None).is_none() {
        return Err(card_err(NO_FONT));
    }
    let now = now.unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0));
    let stem = match exe {
        Some(e) if !e.is_empty() => pp::stem_of(&pp::name(&pp::pathlib_str(e))),
        _ => safe_name(if game.is_empty() { "game" } else { game }),
    };
    let pics = pictures.map(pp::pathlib_str).unwrap_or_else(|| place("Pictures", None));
    let vids = videos.map(pp::pathlib_str).unwrap_or_else(|| place("Videos", None));
    let mut got: HashMap<String, RgbImage> = HashMap::new();
    let mut shot = None;
    if let Some(sp) = find_shot(&pics, &stem) {
        if let Some(im) = load(&sp) {
            shot = Some(Pic { path: sp.clone(), w: im.width() as i64, h: im.height() as i64 });
            got.insert(sp, im);
        }
    }
    let mut still = None;
    let cp = match clip {
        Clip::Auto => {
            still = clip_still(&find_clip(&vids, &stem).unwrap_or_default(), 1.5);
            still.clone()
        }
        Clip::Off => None,
        Clip::Frame(p) => Some(p),
    };
    let r = (|| {
        let mut clip_pic = None;
        if let Some(cp) = &cp {
            if let Some(im) = load(cp) {
                clip_pic = Some(Pic { path: cp.clone(), w: im.width() as i64, h: im.height() as i64 });
                got.insert(cp.clone(), im);
            }
        }
        let p = plan(game, &stem, gpu_name, driver, route, bench, shot.as_ref(), clip_pic.as_ref(), version, now)?;
        std::fs::create_dir_all(&pics).map_err(|_| card_err(no_write(&pics)))?;
        let out = out_path(&pics, &stem, now)?;
        render(&p, &out, &got)?;
        Ok(out)
    })();
    if let Some(s) = still {
        let _ = std::fs::remove_file(s);
    }
    r
}
