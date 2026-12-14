//! Words on the card: skrifa's outlines, filled by a signed-area
//! accumulation rasteriser (the font-rs method). Unhinted and without
//! kerning; Pillow's FreeType output differs by a fraction of a pixel,
//! which is why the diff compares plans and files, not pixels.

use image::RgbImage;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, MetadataProvider};

#[derive(Clone, Copy)]
struct P {
    x: f32,
    y: f32,
}

struct Pen {
    lines: Vec<(P, P)>,
    start: P,
    cur: P,
    ox: f32,
    base: f32,
}

impl Pen {
    fn pt(&self, x: f32, y: f32) -> P {
        P { x: self.ox + x, y: self.base - y }
    }
    fn to(&mut self, p: P) {
        self.lines.push((self.cur, p));
        self.cur = p;
    }
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.pt(x, y);
        self.start = p;
        self.cur = p;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.pt(x, y);
        self.to(p);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (a, c, b) = (self.cur, self.pt(cx, cy), self.pt(x, y));
        const N: usize = 8;
        for i in 1..=N {
            let t = i as f32 / N as f32;
            let u = 1.0 - t;
            self.to(P { x: u * u * a.x + 2.0 * u * t * c.x + t * t * b.x, y: u * u * a.y + 2.0 * u * t * c.y + t * t * b.y });
        }
    }
    fn curve_to(&mut self, c0x: f32, c0y: f32, c1x: f32, c1y: f32, x: f32, y: f32) {
        let (a, c0, c1, b) = (self.cur, self.pt(c0x, c0y), self.pt(c1x, c1y), self.pt(x, y));
        const N: usize = 12;
        for i in 1..=N {
            let t = i as f32 / N as f32;
            let u = 1.0 - t;
            let (w0, w1, w2, w3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.to(P { x: w0 * a.x + w1 * c0.x + w2 * c1.x + w3 * b.x, y: w0 * a.y + w1 * c0.y + w2 * c1.y + w3 * b.y });
        }
    }
    fn close(&mut self) {
        let s = self.start;
        if s.x != self.cur.x || s.y != self.cur.y {
            self.to(s);
        }
    }
}

/// Coverage of a set of closed lines over a w x h grid (row major).
fn fill(lines: &[(P, P)], w: usize, h: usize) -> Vec<f32> {
    let mut a = vec![0f32; w * h + 2];
    for &(p0, p1) in lines {
        if p0.y == p1.y {
            continue;
        }
        let (dir, p0, p1) = if p0.y < p1.y { (1.0, p0, p1) } else { (-1.0, p1, p0) };
        let dxdy = (p1.x - p0.x) / (p1.y - p0.y);
        let mut x = p0.x;
        let y0 = p0.y.max(0.0) as usize;
        if p0.y < 0.0 {
            x -= p0.y * dxdy;
        }
        let yend = (p1.y.ceil().max(0.0) as usize).min(h);
        for y in y0..yend {
            let row = y * w;
            let dy = ((y + 1) as f32).min(p1.y) - (y as f32).max(p0.y);
            let xnext = x + dxdy * dy;
            let d = dy * dir;
            let (x0, x1) = if x < xnext { (x, xnext) } else { (xnext, x) };
            let x0f = x0.floor();
            let x0i = x0f.max(0.0) as usize;
            let x1c = x1.ceil();
            let x1i = x1c.max(0.0) as usize;
            let at = |i: usize| (row + i).min(w * h + 1);
            if x1i <= x0i + 1 {
                let xmf = 0.5 * (x + xnext) - x0f;
                a[at(x0i)] += d - d * xmf;
                a[at(x0i + 1)] += d * xmf;
            } else {
                let s = (x1 - x0).recip();
                let x0r = x0 - x0f;
                let a0 = 0.5 * s * (1.0 - x0r) * (1.0 - x0r);
                let x1r = x1 - x1c + 1.0;
                let am = 0.5 * s * x1r * x1r;
                a[at(x0i)] += d * a0;
                if x1i == x0i + 2 {
                    a[at(x0i + 1)] += d * (1.0 - a0 - am);
                } else {
                    let a1 = s * (1.5 - x0r);
                    a[at(x0i + 1)] += d * (a1 - a0);
                    for xi in x0i + 2..x1i - 1 {
                        a[at(xi)] += d * s;
                    }
                    let a2 = a1 + (x1i - x0i - 3) as f32 * s;
                    a[at(x1i - 1)] += d * (1.0 - a2 - am);
                }
                a[at(x1i)] += d * am;
            }
            x = xnext;
        }
    }
    let mut acc = 0f32;
    a.truncate(w * h);
    for v in a.iter_mut() {
        acc += *v;
        *v = acc.abs().min(1.0);
    }
    a
}

/// Write `text` with its top-left at (x, y), the top being the font's
/// ascender line (Pillow's default anchor). Returns false for a font file
/// skrifa cannot read.
pub fn draw(img: &mut RgbImage, font: &[u8], size: f32, x: i32, y: i32, color: [u8; 3], text: &str) -> bool {
    let Ok(f) = FontRef::new(font) else { return false };
    let sz = Size::new(size);
    let loc = LocationRef::default();
    let base = y as f32 + f.metrics(sz, loc).ascent;
    let cmap = f.charmap();
    let outlines = f.outline_glyphs();
    let gm = f.glyph_metrics(sz, loc);
    let mut pen = Pen { lines: Vec::new(), start: P { x: 0.0, y: 0.0 }, cur: P { x: 0.0, y: 0.0 }, ox: x as f32, base };
    for ch in text.chars() {
        let gid = cmap.map(ch).unwrap_or_default();
        if let Some(g) = outlines.get(gid) {
            let _ = g.draw(DrawSettings::unhinted(sz, loc), &mut pen);
        }
        pen.ox += gm.advance_width(gid).unwrap_or(0.0);
    }
    if pen.lines.is_empty() {
        return true;
    }
    let (mut minx, mut miny, mut maxx, mut maxy) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (a, b) in &pen.lines {
        for p in [a, b] {
            minx = minx.min(p.x);
            miny = miny.min(p.y);
            maxx = maxx.max(p.x);
            maxy = maxy.max(p.y);
        }
    }
    let ox = minx.floor() - 1.0;
    let oy = miny.floor() - 1.0;
    let w = (maxx.ceil() - ox) as usize + 2;
    let h = (maxy.ceil() - oy) as usize + 1;
    let local: Vec<(P, P)> = pen
        .lines
        .iter()
        .map(|(a, b)| (P { x: a.x - ox, y: a.y - oy }, P { x: b.x - ox, y: b.y - oy }))
        .collect();
    let cov = fill(&local, w, h);
    let (iw, ih) = (img.width() as i64, img.height() as i64);
    for row in 0..h {
        let py = oy as i64 + row as i64;
        if py < 0 || py >= ih {
            continue;
        }
        for col in 0..w {
            let c = cov[row * w + col];
            if c <= 0.0 {
                continue;
            }
            let px = ox as i64 + col as i64;
            if px < 0 || px >= iw {
                continue;
            }
            let dst = img.get_pixel_mut(px as u32, py as u32);
            for k in 0..3 {
                let v = dst.0[k] as f32 * (1.0 - c) + color[k] as f32 * c;
                dst.0[k] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    true
}
