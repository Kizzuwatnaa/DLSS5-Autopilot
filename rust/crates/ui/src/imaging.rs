//! Pictures without an image library: GDI+ (in every Windows)
//! (core/ui/imaging.py).
//!
//! A game's art is JPEG; pulling in an image crate would add one more thing
//! antivirus heuristics look at, so decoding, scaling, darkening and fading
//! all happen inside gdiplus.dll, exactly as the Tk window did them, and
//! the same bicubic filter gives the same pixels.
//!
//! Every function returns RGB bytes (top-down, 3 per pixel) or None, and
//! never fails loudly for a missing or unreadable file - a game without art
//! simply gets the plain tile. Safe to call from a worker thread; textures
//! are made on the UI thread (`texture`).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use windows_sys::Win32::Graphics::GdiPlus as gp;

use crate::theme::Rgb;

const RGB24: i32 = 0x0002_1808;
const ARGB32: i32 = 0x0026_200A;
const WRAP_TILE_FLIP: i32 = 3;
const UNIT_PIXEL: i32 = 2;

static STARTED: OnceLock<bool> = OnceLock::new();

/// The tallest the game page's hero band may be (0: no cap), set by the game
/// page to 40% of the view so the actions under it stay on screen at 200%.
pub static HERO_MAX: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// gdiplus.dll, started once for the process; false where it is missing.
pub(crate) fn gdip() -> bool {
    *STARTED.get_or_init(|| unsafe {
        let mut tok: usize = 0;
        let input = gp::GdiplusStartupInput { GdiplusVersion: 1, DebugEventCallback: 0, SuppressBackgroundThread: 0, SuppressExternalCodecs: 0 };
        gp::GdiplusStartup(&mut tok, &input, std::ptr::null_mut()) == 0
    })
}

fn argb(c: Rgb, a: i32) -> u32 {
    ((a.clamp(0, 255) as u32) << 24) | ((c.0 as u32) << 16) | ((c.1 as u32) << 8) | c.2 as u32
}

fn wide(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

struct Img(*mut gp::GpImage, i32, i32);

impl Drop for Img {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { gp::GdipDisposeImage(self.0) };
        }
    }
}

struct Gfx(*mut gp::GpGraphics);

impl Drop for Gfx {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { gp::GdipDeleteGraphics(self.0) };
        }
    }
}

fn load(path: Option<&Path>) -> Option<Img> {
    let path = path?;
    let w = wide(path);
    let mut img: *mut gp::GpImage = std::ptr::null_mut();
    unsafe {
        if gp::GdipLoadImageFromFile(w.as_ptr(), &mut img) != 0 || img.is_null() {
            return None;
        }
        let (mut iw, mut ih) = (0u32, 0u32);
        gp::GdipGetImageWidth(img, &mut iw);
        gp::GdipGetImageHeight(img, &mut ih);
        let im = Img(img, iw as i32, ih as i32);
        if iw == 0 || ih == 0 {
            return None;
        }
        Some(im)
    }
}

fn canvas(w: i32, h: i32, fmt: i32) -> Option<(Img, Gfx)> {
    let mut bmp: *mut gp::GpBitmap = std::ptr::null_mut();
    let mut g: *mut gp::GpGraphics = std::ptr::null_mut();
    unsafe {
        if gp::GdipCreateBitmapFromScan0(w, h, 0, fmt, std::ptr::null(), &mut bmp) != 0 || bmp.is_null() {
            return None;
        }
        let img = Img(bmp as *mut gp::GpImage, w, h);
        gp::GdipGetImageGraphicsContext(img.0, &mut g);
        gp::GdipSetInterpolationMode(g, 7); // high quality bicubic
        gp::GdipSetPixelOffsetMode(g, 4); // half pixel: no edge shift
        Some((img, Gfx(g)))
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw(g: &Gfx, img: &Img, dx: i32, dy: i32, dw: i32, dh: i32, sx: i32, sy: i32, sw: i32, sh: i32) {
    gp::GdipDrawImageRectRectI(g.0, img.0, dx, dy, dw, dh, sx, sy, sw, sh, UNIT_PIXEL, std::ptr::null(), 0, std::ptr::null_mut());
}

#[allow(clippy::too_many_arguments)]
fn fill(g: &Gfx, colour: Rgb, alpha: i32, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        let mut br: *mut gp::GpSolidFill = std::ptr::null_mut();
        gp::GdipCreateSolidFill(argb(colour, alpha), &mut br);
        gp::GdipFillRectangleI(g.0, br as *mut gp::GpBrush, x, y, w, h);
        gp::GdipDeleteBrush(br as *mut gp::GpBrush);
    }
}

fn gradient(g: &Gfx, colour: Rgb, p1: (i32, i32), p2: (i32, i32), a1: i32, a2: i32, rect: (i32, i32, i32, i32)) {
    unsafe {
        let mut br: *mut gp::GpLineGradient = std::ptr::null_mut();
        let (q1, q2) = (gp::Point { X: p1.0, Y: p1.1 }, gp::Point { X: p2.0, Y: p2.1 });
        gp::GdipCreateLineBrushI(&q1, &q2, argb(colour, a1), argb(colour, a2), WRAP_TILE_FLIP, &mut br);
        gp::GdipFillRectangleI(g.0, br as *mut gp::GpBrush, rect.0, rect.1, rect.2, rect.3);
        gp::GdipDeleteBrush(br as *mut gp::GpBrush);
    }
}

fn rgb_out(bmp: &Img, w: i32, h: i32) -> Vec<u8> {
    unsafe {
        let mut d: gp::BitmapData = std::mem::zeroed();
        let r = gp::Rect { X: 0, Y: 0, Width: w, Height: h };
        gp::GdipBitmapLockBits(bmp.0 as *mut gp::GpBitmap, &r, 1, RGB24, &mut d);
        let stride = d.Stride.unsigned_abs() as usize;
        let raw = std::slice::from_raw_parts(d.Scan0 as *const u8, stride * h as usize);
        let mut out = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h as usize {
            let line = &raw[y * stride..y * stride + w as usize * 3];
            for px in line.chunks_exact(3) {
                out.extend_from_slice(&[px[2], px[1], px[0]]); // BGR -> RGB
            }
        }
        gp::GdipBitmapUnlockBits(bmp.0 as *mut gp::GpBitmap, &mut d);
        out
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_fitted(g: &Gfx, img: &Img, w: i32, h: i32, cover: bool, focus_y: f64) {
    let (sw, sh) = (img.1 as f64, img.2 as f64);
    unsafe {
        if cover {
            let s = (w as f64 / sw).max(h as f64 / sh);
            let (cw, ch) = (((w as f64 / s) as i32).max(1), ((h as f64 / s) as i32).max(1));
            draw(g, img, 0, 0, w, h, (img.1 - cw).div_euclid(2), ((img.2 - ch) as f64 * focus_y) as i32, cw, ch);
        } else {
            let s = (w as f64 / sw).min(h as f64 / sh);
            let (dw, dh) = (((sw * s) as i32).max(1), ((sh * s) as i32).max(1));
            draw(g, img, (w - dw).div_euclid(2), (h - dh).div_euclid(2), dw, dh, 0, 0, img.1, img.2);
        }
    }
}

/// `path` fitted into w x h: cropped to fill (cover) or letterboxed on bg.
#[allow(clippy::too_many_arguments)]
pub fn picture(path: &Path, w: i32, h: i32, bg: Rgb, cover: bool, focus_y: f64, dim: i32) -> Option<Vec<u8>> {
    if !gdip() || w < 1 || h < 1 {
        return None;
    }
    let img = load(Some(path))?;
    let (bmp, g) = canvas(w, h, RGB24)?;
    unsafe { gp::GdipGraphicsClear(g.0, argb(bg, 255)) };
    draw_fitted(&g, &img, w, h, cover, focus_y);
    if dim != 0 {
        fill(&g, Rgb(0, 0, 0), dim, 0, 0, w, h);
    }
    drop(g);
    Some(rgb_out(&bmp, w, h))
}

/// colour at alpha_top over bg, fading to bg at the bottom.
pub fn gradient_band(w: i32, h: i32, bg: Rgb, colour: Rgb, alpha_top: i32) -> Option<Vec<u8>> {
    if !gdip() || w < 1 || h < 1 {
        return None;
    }
    let (bmp, g) = canvas(w, h, RGB24)?;
    unsafe { gp::GdipGraphicsClear(g.0, argb(bg, 255)) };
    gradient(&g, colour, (0, -1), (0, h + 1), alpha_top, 0, (0, 0, w, h));
    drop(g);
    Some(rgb_out(&bmp, w, h))
}

/// A sharp game page: (rgb, height of the art band, whether a logo was drawn).
///
/// The hero (Steam's is 1920x620) is drawn across the width at its own
/// aspect, so a normal window only ever scales it down; the rest of the page
/// takes its colour from the blurred copy; the join fades row by row through
/// an alpha ramp; the left side is darkened where the words go; the game's
/// transparent logo sits in logo_box.
#[allow(clippy::too_many_arguments)]
pub fn backdrop(
    hero: Option<&Path>,
    blur: Option<&Path>,
    logo: Option<&Path>,
    w: i32,
    h: i32,
    bg: Rgb,
    logo_box: Option<(i32, i32, i32, i32)>,
    text_side: f64,
) -> (Option<Vec<u8>>, i32, bool) {
    if !gdip() || w < 1 || h < 1 {
        return (None, 0, false);
    }
    let himg = load(hero);
    let mut bimg = load(blur.or(hero));
    let limg = load(logo);
    // Epic's key art is 16:9 and a picture chosen by hand can be anything: a
    // hero taller than Steam's 1920x620 is cropped to that shape (from near
    // its top, where the faces and titles are).
    let (mut hw, mut hh, mut hy) = (0, 0, 0);
    if let Some(hi) = &himg {
        hw = hi.1;
        hh = hi.2;
        if (hh as i64) * 1920 > (hw as i64) * 620 {
            let full = hh;
            hh = ((hw as i64 * 620).div_euclid(1920) as i32).max(1);
            hy = ((full - hh) as f64 * 0.3) as i32;
        }
    }
    let mut band = if himg.is_some() { (w as f64 * hh as f64 / hw as f64) as i32 } else { (h as f64 * 0.45) as i32 };
    // a band taller than the cap is cropped (from near its top), never squeezed
    let cap = HERO_MAX.load(std::sync::atomic::Ordering::Relaxed);
    if cap > 0 && band > cap && himg.is_some() {
        let keep = ((hw as i64 * cap as i64).div_euclid(w.max(1) as i64) as i32).max(1);
        hy += ((hh - keep) as f64 * 0.3) as i32;
        hh = keep;
        band = cap;
    }
    let Some((dst, g)) = canvas(w, h, RGB24) else { return (None, 0, false) };
    let Some((amb, ga)) = canvas(w, h, RGB24) else { return (None, 0, false) };
    unsafe {
        // 1. ambient: the blurred copy stretched over the page, darkened
        gp::GdipGraphicsClear(ga.0, argb(bg, 255));
        if bimg.is_some() && blur.is_none() {
            // no blurred copy (Epic, a picture chosen by hand): shrunk to a
            // few pixels and scaled back up, it is a blur
            let bi = bimg.take().unwrap();
            let sw_ = 32;
            let sh_ = ((32 * bi.2).div_euclid(bi.1.max(1))).max(1);
            if let Some((small, gs)) = canvas(sw_, sh_, RGB24) {
                draw(&gs, &bi, 0, 0, sw_, sh_, 0, 0, bi.1, bi.2);
                drop(gs);
                bimg = Some(small);
            }
        }
        if let Some(bi) = &bimg {
            draw(&ga, bi, -8, -8, w + 16, h + 16, 0, 0, bi.1, bi.2);
        }
        fill(&ga, bg, 205, 0, 0, w, h);
        drop(ga);
        draw(&g, &amb, 0, 0, w, h, 0, 0, w, h);
        if let Some(hi) = &himg {
            // 2. the hero, sharp, at its own aspect
            draw(&g, hi, 0, 0, w, band, 0, hy, hw, hh);
            gradient(&g, Rgb(0, 0, 0), (0, -1), (0, band.div_euclid(3)), 90, 0, (0, 0, w, band.div_euclid(3)));
            // 3. its lower part melts into the ambient
            let y0 = (band as f64 * 0.42) as i32;
            let fh = band - y0 + 2;
            if let Some((ov, go)) = canvas(w, fh, ARGB32) {
                draw(&go, &amb, 0, 0, w, fh, 0, y0, w, fh);
                drop(go);
                let mut d: gp::BitmapData = std::mem::zeroed();
                let r = gp::Rect { X: 0, Y: 0, Width: w, Height: fh };
                gp::GdipBitmapLockBits(ov.0 as *mut gp::GpBitmap, &r, 3, ARGB32, &mut d);
                let stride = d.Stride.unsigned_abs() as usize;
                let raw = std::slice::from_raw_parts_mut(d.Scan0 as *mut u8, stride * fh as usize);
                for row in 0..fh as usize {
                    let a = (255.0 * ((row as f64 + 1.0) / fh as f64).powf(1.25)).min(255.0) as u8;
                    let o = row * stride;
                    for x in 0..w as usize {
                        raw[o + x * 4 + 3] = a;
                    }
                }
                gp::GdipBitmapUnlockBits(ov.0 as *mut gp::GpBitmap, &mut d);
                draw(&g, &ov, 0, y0, w, fh, 0, 0, w, fh);
            }
        }
        // 4. the side the words sit on, the full height so there is no seam
        let side = (w as f64 * text_side) as i32;
        gradient(&g, Rgb(0, 0, 0), (0, 0), (side + 1, 0), 140, 0, (0, 0, side, h));
        // 4a. the page below the art ends in the plain window colour, so a
        //     page taller than the picture scrolls on without an edge. After
        //     the side shade, not before: shading the faded tail left its
        //     bottom row darker than the window.
        let tail = (h as f64 * 0.3) as i32;
        gradient(&g, bg, (0, h - tail - 1), (0, h + 1), 0, 255, (0, h - tail, w, tail));
        // 5. the logo, alpha kept
        let mut drawn = false;
        if let (Some(li), Some((bx, by, bwid, bht))) = (&limg, logo_box) {
            let s = (bwid as f64 / li.1 as f64).min(bht as f64 / li.2 as f64);
            let (dw, dh) = (((li.1 as f64 * s) as i32).max(1), ((li.2 as f64 * s) as i32).max(1));
            draw(&g, li, bx, by + bht - dh, dw, dh, 0, 0, li.1, li.2);
            drawn = true;
        }
        drop(g);
        (Some(rgb_out(&dst, w, h)), band, drawn)
    }
}

/// The executable's own icon on bg, for games without store art.
pub fn exe_icon(exe: &Path, size: i32, bg: Rgb) -> Option<Vec<u8>> {
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::Shell::SHDefExtractIconW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, DrawIconEx, HICON};
    if size < 1 {
        return None;
    }
    let w = wide(exe);
    unsafe {
        let mut hicon: HICON = std::ptr::null_mut();
        if SHDefExtractIconW(w.as_ptr(), 0, 0, &mut hicon, std::ptr::null_mut(), size as u32) != 0 || hicon.is_null() {
            return None;
        }
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = size;
        bmi.bmiHeader.biHeight = -size;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        let dib = CreateDIBSection(dc, &bmi, 0, &mut bits, std::ptr::null_mut(), 0);
        let mut out = None;
        if !dib.is_null() && !bits.is_null() {
            let old = SelectObject(dc, dib);
            let n = (size * size) as usize;
            let px = std::slice::from_raw_parts_mut(bits as *mut u8, n * 4);
            for p in px.chunks_exact_mut(4) {
                p.copy_from_slice(&[bg.2, bg.1, bg.0, 255]);
            }
            DrawIconEx(dc, 0, 0, hicon, size, size, 0, std::ptr::null_mut(), 3);
            let mut rgb = Vec::with_capacity(n * 3);
            for p in px.chunks_exact(4) {
                rgb.extend_from_slice(&[p[2], p[1], p[0]]);
            }
            SelectObject(dc, old);
            out = Some(rgb);
        }
        if !dib.is_null() {
            DeleteObject(dib);
        }
        DeleteDC(dc);
        DestroyIcon(hicon);
        out
    }
}

static LUT: OnceLock<Mutex<HashMap<i64, [u8; 256]>>> = OnceLock::new();

pub fn brightness(buf: &[u8], k: f64) -> Vec<u8> {
    let key = (crate::theme::round_half_even(k * 1000.0)) as i64;
    let lut = {
        let m = LUT.get_or_init(|| Mutex::new(HashMap::new()));
        let mut m = m.lock().unwrap_or_else(|e| e.into_inner());
        *m.entry(key).or_insert_with(|| {
            let mut t = [0u8; 256];
            for (i, v) in t.iter_mut().enumerate() {
                *v = ((i as f64 * k) as i64).min(255) as u8;
            }
            t
        })
    };
    buf.iter().map(|b| lut[*b as usize]).collect()
}

/// An egui texture from RGB bytes. UI thread.
pub fn texture(ctx: &egui::Context, name: &str, rgb: &[u8], w: usize, h: usize) -> TextureHandle {
    let img = ColorImage::from_rgb([w, h], rgb);
    ctx.load_texture(name, img, TextureOptions::LINEAR)
}

// colorsys, as Python has it
fn rgb_to_hsv(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let maxc = r.max(g).max(b);
    let minc = r.min(g).min(b);
    let v = maxc;
    if minc == maxc {
        return (0.0, 0.0, v);
    }
    let rangec = maxc - minc;
    let s = rangec / maxc;
    let rc = (maxc - r) / rangec;
    let gc = (maxc - g) / rangec;
    let bc = (maxc - b) / rangec;
    let h = if r == maxc {
        bc - gc
    } else if g == maxc {
        2.0 + rc - bc
    } else {
        4.0 + gc - rc
    };
    ((h / 6.0).rem_euclid(1.0), s, v)
}

fn hsv_to_rgb(h: f64, s: f64, v: f64) -> (f64, f64, f64) {
    if s == 0.0 {
        return (v, v, v);
    }
    let i = (h * 6.0) as i64; // int() truncates
    let f = h * 6.0 - i as f64;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    match i.rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    }
}

/// The colour a small picture is about: its strongest hue, made bright.
///
/// Pass a thumbnail (e.g. picture(path, 24, 36)). None when the picture is
/// grey or missing, so the caller keeps the tool's own accent.
pub fn accent(buf: Option<&[u8]>) -> Option<Rgb> {
    let buf = buf?;
    if buf.is_empty() {
        return None;
    }
    // insertion order matters for max() ties: Python's dict keeps it
    let mut order: Vec<i64> = Vec::new();
    let mut buckets: HashMap<i64, [f64; 4]> = HashMap::new();
    let mut i = 0;
    while i + 2 < buf.len() {
        let (r, g, b) = (buf[i] as f64 / 255.0, buf[i + 1] as f64 / 255.0, buf[i + 2] as f64 / 255.0);
        i += 3;
        let (hue, s, v) = rgb_to_hsv(r, g, b);
        if s < 0.25 || v < 0.2 {
            continue;
        }
        let wgt = s * s * v;
        let key = ((hue * 12.0) as i64).rem_euclid(12);
        let acc = buckets.entry(key).or_insert_with(|| {
            order.push(key);
            [0.0; 4]
        });
        acc[0] += wgt;
        acc[1] += r * wgt;
        acc[2] += g * wgt;
        acc[3] += b * wgt;
    }
    // max(values, key=weight): the first of equal weights wins
    let mut best: Option<[f64; 4]> = None;
    for k in &order {
        let a = buckets[k];
        if best.is_none_or(|b| a[0] > b[0]) {
            best = Some(a);
        }
    }
    let [wt, r, g, b] = best?;
    if wt < 0.5 {
        return None;
    }
    let (hue, s, _v) = rgb_to_hsv(r / wt, g / wt, b / wt);
    let (r, g, b) = hsv_to_rgb(hue, 0.78f64.min(0.5f64.max(s)), 0.92);
    let c = |x: f64| crate::theme::round_half_even(x * 255.0) as u8;
    Some(Rgb(c(r), c(g), c(b)))
}
