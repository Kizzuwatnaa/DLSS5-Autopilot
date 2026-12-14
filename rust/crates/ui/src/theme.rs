//! Colours, type, glyphs and scale for the whole window - one place
//! (core/ui/theme.py).
//!
//! Every screen and dialog takes its look from here, so a colour changed once
//! changes everywhere and no dialog drifts into a look of its own.
//!
//! Units: the window runs egui at one point per physical pixel (shell.rs sets
//! it), so every length here is in physical pixels and `px()` does the
//! scaling, rounded the way Python's round() does - exactly the Tk window's
//! numbers.

use std::sync::atomic::{AtomicU64, Ordering};

use eframe::egui::Color32;

/// A #rrggbb colour. Kept as the hex the Python uses, so mix() and ink_on()
/// give the same answers byte for byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const fn hex(v: u32) -> Rgb {
        Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }
    pub fn parse(s: &str) -> Option<Rgb> {
        let s = s.strip_prefix('#')?;
        if s.len() != 6 {
            return None;
        }
        u32::from_str_radix(s, 16).ok().map(Rgb::hex)
    }
    pub fn c(self) -> Color32 {
        Color32::from_rgb(self.0, self.1, self.2)
    }
    /// The colour at this opacity (0..=255) - for the scrim and fades.
    pub fn a(self, alpha: u8) -> Color32 {
        Color32::from_rgba_unmultiplied(self.0, self.1, self.2, alpha)
    }
    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

impl From<Rgb> for Color32 {
    fn from(r: Rgb) -> Color32 {
        r.c()
    }
}

pub const BG: Rgb = Rgb::hex(0x0a0b0d); // window ground
pub const RAIL: Rgb = Rgb::hex(0x0d0e11); // the navigation rail
pub const SURF: Rgb = Rgb::hex(0x14161a); // fields, rows, panels
pub const SURF2: Rgb = Rgb::hex(0x1b1e23); // buttons, menus, a raised surface
pub const LINE: Rgb = Rgb::hex(0x23272d); // hairlines, hover on SURF2
pub const TEXT: Rgb = Rgb::hex(0xece9e2);
pub const MUTED: Rgb = Rgb::hex(0x8c929b);
pub const DIM: Rgb = Rgb::hex(0x5a6069);
pub const AMBER: Rgb = Rgb::hex(0xe6ac50); // the tool's own accent; a game page uses the game's
pub const OK: Rgb = Rgb::hex(0x86d493);
pub const WARN: Rgb = Rgb::hex(0xec6f5f);
pub const LOG_BG: Rgb = Rgb::hex(0x08090b);

pub const MONO_FAMILIES: [&str; 3] = ["Cascadia Mono", "Consolas", "Courier New"];
pub const ICON_FAMILIES: [&str; 3] = ["Segoe Fluent Icons", "Segoe MDL2 Assets", "Segoe UI Symbol"];

/// Segoe MDL2 Assets / Fluent Icons code points (the same in both)
pub const GLYPH: &[(&str, char)] = &[
    ("search", '\u{e721}'), ("scan", '\u{e72c}'), ("gear", '\u{e713}'), ("play", '\u{e768}'),
    ("check", '\u{e73e}'), ("cross", '\u{e711}'), ("game", '\u{e7fc}'), ("video", '\u{e714}'),
    ("remix", '\u{e706}'), ("help", '\u{e897}'), ("eye", '\u{e7b3}'), ("down", '\u{e70d}'),
    ("up", '\u{e70e}'), ("back", '\u{e72b}'), ("folder", '\u{e8b7}'), ("trash", '\u{e74d}'),
    ("compare", '\u{e8a9}'), ("people", '\u{e716}'), ("pilot", '\u{e709}'),
    ("close", '\u{e8bb}'), ("add", '\u{e710}'), ("warn", '\u{e7ba}'), ("info", '\u{e946}'),
    ("bug", '\u{ebe8}'), ("copy", '\u{e8c8}'), ("download", '\u{e896}'), ("link", '\u{e71b}'),
    ("hide", '\u{ed1a}'), ("more", '\u{e712}'), ("refresh", '\u{e72c}'), ("save", '\u{e74e}'),
    ("camera", '\u{e722}'), ("headset", '\u{e95b}'), ("screen", '\u{e7f4}'), ("file", '\u{e8a5}'),
    ("update", '\u{e777}'), ("chip", '\u{e950}'), ("deck", '\u{e8cc}'),
];

/// T.GLYPH.get(name, name): a name that is not a glyph is drawn as itself.
pub fn glyph(name: &str) -> String {
    GLYPH.iter().find(|(n, _)| *n == name).map(|(_, c)| c.to_string()).unwrap_or_else(|| name.to_string())
}

static SCALE_BITS: AtomicU64 = AtomicU64::new(0x3FF0_0000_0000_0000); // 1.0f64

/// Pixels per 96-DPI pixel, set once at start.
pub fn scale() -> f64 {
    f64::from_bits(SCALE_BITS.load(Ordering::Relaxed))
}

pub fn set_scale(dpi: f64) {
    let s = (dpi / 96.0).max(1.0);
    SCALE_BITS.store(s.to_bits(), Ordering::Relaxed);
}

/// Python's round(): halves go to the even neighbour.
pub fn round_half_even(v: f64) -> f64 {
    let r = v.round();
    if (v - v.trunc()).abs() == 0.5 {
        2.0 * (v / 2.0).round()
    } else {
        r
    }
}

/// A layout length in pixels at the current scale.
pub fn px(n: f64) -> f32 {
    round_half_even(n * scale()).max(1.0) as f32
}

/// A font request: Tk's (family, points, weight).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Font {
    pub pt: f32,
    pub bold: bool,
    pub icons: bool,
}

/// Type. Sizes are points, which the window scales with the display.
pub fn mono(size: f32, bold: bool) -> Font {
    Font { pt: size, bold, icons: false }
}

pub fn icons(size: f32) -> Font {
    Font { pt: size, bold: false, icons: true }
}

impl Font {
    /// The em height in pixels, as Tk asks GDI for it: -(points * dpi / 72),
    /// rounded half up (Tk's own "+ 0.5").
    pub fn em_px(&self) -> f32 {
        ((self.pt as f64 * scale() * 96.0 / 72.0) + 0.5).floor().max(1.0) as f32
    }
}

pub fn width(text: &str, font: Font) -> f32 {
    crate::fonts::width(text, font)
}

/// The text, cut with an ellipsis where it would not fit in `room` px.
pub fn fit(text: &str, font: Font, room: f32) -> String {
    if width(text, font) <= room {
        return text.to_string();
    }
    let mut t: Vec<char> = text.chars().collect();
    while !t.is_empty() {
        let s: String = t.iter().collect::<String>() + "\u{2026}";
        if width(&s, font) <= room {
            break;
        }
        t.pop();
    }
    let s: String = t.iter().collect();
    s.trim_end().to_string() + "\u{2026}"
}

pub const API_NAMES: &[(&str, &str)] = &[
    ("DX8", "DirectX 8"), ("DX9", "DirectX 9"), ("DX10", "DirectX 10"), ("DX11", "DirectX 11"),
    ("DX12", "DirectX 12"), ("OPENGL", "OpenGL"), ("VULKAN", "Vulkan"),
];

pub fn api_name(api: Option<&str>) -> String {
    let raw = api.unwrap_or("");
    let key = raw.to_uppercase().replace(' ', "");
    match API_NAMES.iter().find(|(k, _)| *k == key) {
        Some((_, v)) => v.to_string(),
        None => if raw.is_empty() { "?".to_string() } else { raw.to_string() },
    }
}

/// a route nobody has proven yet: not a failure, so not the failure red
pub const UNTRIED: Rgb = Rgb::hex(0xa8916a);

/// the level of a route, as a calm status colour (red is for failures only)
pub fn level_colour(level: &str) -> Rgb {
    match level {
        "stable" => OK,
        "beta" => AMBER,
        _ => UNTRIED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rounding_is_pythons() {
        assert_eq!(round_half_even(2.5), 2.0);
        assert_eq!(round_half_even(3.5), 4.0);
        assert_eq!(round_half_even(-2.5), -2.0);
        assert_eq!(round_half_even(2.4), 2.0);
    }
    #[test]
    fn api_names() {
        assert_eq!(api_name(Some("dx 11")), "DirectX 11");
        assert_eq!(api_name(None), "?");
        assert_eq!(api_name(Some("Glide")), "Glide");
    }
}
