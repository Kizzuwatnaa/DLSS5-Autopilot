//! Windows' part of the window: DPI, the title bar, the icon (core/ui/win.py).
//!
//! egui draws the client area only; the frame is Windows'. Without these a
//! dark app comes with a white title bar, and a 125%/150% display stretches
//! the whole window like a bitmap.

use std::path::PathBuf;

use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, GetSystemMetrics, GetWindowTextW, IsWindowVisible, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

use crate::theme::{self as T, Rgb};

/// Per-monitor DPI awareness, before the first window exists.
pub fn dpi_aware() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn system_dpi() -> u32 {
    let d = unsafe { GetDpiForSystem() };
    if d == 0 { 96 } else { d }
}

/// `hwnd` as the integer Windows hands out (own_window's answer).
pub fn window_dpi(hwnd: isize) -> u32 {
    let d = unsafe { GetDpiForWindow(hwnd as HWND) };
    if d == 0 { 96 } else { d }
}

/// The primary screen in physical pixels (Tk's winfo_screenwidth/height).
pub fn screen() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

/// The whole desktop: (x, y, w, h) across every monitor (winfo_vroot*).
pub fn desktop() -> (i32, i32, i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

pub const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");
pub const ICON_ICO: &[u8] = include_bytes!("../assets/icon.ico");

pub fn ico_path() -> PathBuf {
    let f = dlss5_prefs::file();
    f.parent().map(|p| p.to_path_buf()).unwrap_or_default().join("dlss5-autopilot.ico")
}

/// The .ico beside settings.json, rewritten only when it differs.
pub fn write_ico() {
    let ico = ico_path();
    if std::fs::read(&ico).ok().as_deref() == Some(ICON_ICO) {
        return;
    }
    if let Some(p) = ico.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let _ = std::fs::write(&ico, ICON_ICO);
}

fn colorref(c: Rgb) -> u32 {
    ((c.2 as u32) << 16) | ((c.1 as u32) << 8) | c.0 as u32
}

/// The title bar in the window's colours (Windows 10 20H1 dark mode, Windows
/// 11 caption and text colour; older systems ignore the calls).
pub fn dark_titlebar(hwnd: isize) {
    let hwnd = hwnd as HWND;
    for (attr, val) in [(20u32, 1u32), (35, colorref(T::RAIL)), (36, colorref(T::MUTED)), (34, colorref(T::LINE))] {
        unsafe {
            DwmSetWindowAttribute(hwnd, attr, &val as *const u32 as *const core::ffi::c_void, 4);
        }
    }
}

struct Find {
    title: String,
    found: Vec<HWND>,
}

unsafe extern "system" fn each(hwnd: HWND, l: LPARAM) -> BOOL {
    let f = &mut *(l as *mut Find);
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let mut buf = [0u16; 512];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if n > 0 && String::from_utf16_lossy(&buf[..n as usize]).starts_with(&f.title) {
        f.found.push(hwnd);
    }
    1
}

/// This thread's visible top-level window whose title starts with `title`.
pub fn own_window(title: &str) -> Option<isize> {
    let mut f = Find { title: title.to_string(), found: Vec::new() };
    unsafe {
        let tid = windows_sys::Win32::System::Threading::GetCurrentThreadId();
        EnumThreadWindows(tid, Some(each), &mut f as *mut Find as LPARAM);
    }
    f.found.into_iter().next().map(|h| h as isize)
}

/// The 64 px icon as RGBA, for the taskbar. The PNG is our own (8-bit RGBA,
/// not interlaced), so a small reader does.
pub fn icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    png_rgba(ICON_PNG)
}

pub fn png_rgba(data: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    use std::io::Read;
    if data.get(0..8)? != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let mut pos = 8;
    let (mut w, mut h, mut ct, mut depth) = (0u32, 0u32, 0u8, 0u8);
    let mut idat = Vec::new();
    while pos + 8 <= data.len() {
        let len = u32::from_be_bytes(data[pos..pos + 4].try_into().ok()?) as usize;
        let kind = &data[pos + 4..pos + 8];
        let body = data.get(pos + 8..pos + 8 + len)?;
        match kind {
            b"IHDR" => {
                w = u32::from_be_bytes(body[0..4].try_into().ok()?);
                h = u32::from_be_bytes(body[4..8].try_into().ok()?);
                depth = body[8];
                ct = body[9];
                if body[12] != 0 {
                    return None;
                }
            }
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        pos += 12 + len;
    }
    let bpp = match (ct, depth) {
        (6, 8) => 4,
        (2, 8) => 3,
        _ => return None,
    };
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(&idat[..]).read_to_end(&mut raw).ok()?;
    let stride = w as usize * bpp;
    let mut out = vec![0u8; stride * h as usize];
    let mut prev = vec![0u8; stride];
    for y in 0..h as usize {
        let f = *raw.get(y * (stride + 1))?;
        let line = raw.get(y * (stride + 1) + 1..(y + 1) * (stride + 1))?;
        let mut cur = vec![0u8; stride];
        for i in 0..stride {
            let a = if i >= bpp { cur[i - bpp] as i32 } else { 0 };
            let b = prev[i] as i32;
            let c = if i >= bpp { prev[i - bpp] as i32 } else { 0 };
            let x = line[i] as i32;
            let v = match f {
                0 => x,
                1 => x + a,
                2 => x + b,
                3 => x + (a + b) / 2,
                4 => {
                    let p = a + b - c;
                    let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
                    x + if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c }
                }
                _ => return None,
            };
            cur[i] = (v & 0xff) as u8;
        }
        out[y * stride..(y + 1) * stride].copy_from_slice(&cur);
        prev = cur;
    }
    if bpp == 3 {
        out = out.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    }
    Some((out, w, h))
}
