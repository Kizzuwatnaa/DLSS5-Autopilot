//! dlss5_backend::Visual over this crate: a game's art (art.rs), pictures
//! and icons (imaging.rs, GDI+) and the clipboard (Win32), so the real
//! backend answers what core/ui/art.py, imaging.py and Tk's clipboard
//! answered the controllers.

use std::path::{Path, PathBuf};

use dlss5_core::py::err::PyResult;
use dlss5_core::py::json::{Dict, J};
use dlss5_games::Game;

use crate::art::{self, Art, ArtGame};
use crate::imaging;
use crate::theme as T;

pub struct Visual;

fn art_game(g: &Game) -> ArtGame {
    ArtGame {
        name: g.name.py_str(),
        folder: g.folder.clone(),
        exe: g.exe.as_ref().map(PathBuf::from),
        source: dlss5_ctl::pstr(&g.source),
        kind: g.kind.as_str().unwrap_or("game").to_string(),
    }
}

fn path_j(p: &Option<PathBuf>) -> J {
    match p {
        Some(p) => J::s(&p.to_string_lossy()),
        None => J::Null,
    }
}

/// art.Art's fields (accent as Python's "#rrggbb").
fn art_j(a: &Art) -> J {
    let mut d = Dict::new();
    for (k, v) in [("cover", &a.cover), ("hero", &a.hero), ("blur", &a.blur), ("logo", &a.logo), ("exe", &a.exe)] {
        d.set(J::s(k), path_j(v));
    }
    d.set(J::s("accent"), a.accent.map(|c| J::s(&c.to_hex())).unwrap_or(J::Null));
    d.set(J::s("chosen"), J::Bool(a.chosen));
    J::Dict(d)
}

impl dlss5_backend::Visual for Visual {
    fn art_find(&self, g: &Game) -> PyResult<J> {
        Ok(art_j(&art::find(&art_game(g))))
    }
    fn art_peek(&self, g: &Game) -> PyResult<J> {
        Ok(art::peek(&art_game(g)).as_ref().map(art_j).unwrap_or(J::Null))
    }
    fn art_choose(&self, g: &Game, kind: &str, path: &str) -> PyResult<J> {
        Ok(J::s(&art::choose(&art_game(g), kind, path)))
    }
    fn art_reset(&self, g: &Game) -> PyResult<()> {
        art::reset(&art_game(g));
        Ok(())
    }
    fn art_retry(&self) -> PyResult<()> {
        art::retry();
        Ok(())
    }
    fn art_forget(&self) -> PyResult<()> {
        art::forget();
        Ok(())
    }
    /// ctl_library: imaging.picture(a.cover, w, h, bg=T.BG)
    fn picture(&self, path: &str, w: i64, h: i64) -> PyResult<Option<Vec<u8>>> {
        Ok(imaging::picture(Path::new(path), w as i32, h as i32, T::BG, true, 0.5, 0))
    }
    /// ctl_library: imaging.exe_icon(g.exe, size, T.SURF)
    fn exe_icon(&self, exe: &str, size: i64) -> PyResult<Option<Vec<u8>>> {
        Ok(imaging::exe_icon(Path::new(exe), size as i32, T::SURF))
    }
    fn brightness(&self, buf: &[u8], k: f64) -> Vec<u8> {
        imaging::brightness(buf, k)
    }
    fn clipboard(&self) -> Option<String> {
        clip::get()
    }
    fn set_clipboard(&self, text: &str) -> bool {
        if !clip::set(text) {
            return false;
        }
        clip::get().map(|got| got.replace("\r\n", "\n") == text.replace("\r\n", "\n")).unwrap_or(false)
    }
}

/// The Windows clipboard as Unicode text (Tk's clipboard_get/append).
mod clip {
    use windows_sys::Win32::Foundation::{GlobalFree, HANDLE};
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    const CF_UNICODETEXT: u32 = 13;

    /// Another program may hold the clipboard for a moment: a few tries.
    fn open() -> bool {
        for _ in 0..10 {
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        false
    }

    pub fn get() -> Option<String> {
        if !open() {
            return None;
        }
        let out = unsafe {
            let h: HANDLE = GetClipboardData(CF_UNICODETEXT);
            if h.is_null() {
                None
            } else {
                let p = GlobalLock(h) as *const u16;
                if p.is_null() {
                    None
                } else {
                    let mut n = 0usize;
                    while *p.add(n) != 0 {
                        n += 1;
                    }
                    let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                    GlobalUnlock(h);
                    Some(s)
                }
            }
        };
        unsafe { CloseClipboard() };
        out
    }

    pub fn set(text: &str) -> bool {
        let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        if !open() {
            return false;
        }
        let ok = unsafe {
            EmptyClipboard();
            let h = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
            if h.is_null() {
                false
            } else {
                let p = GlobalLock(h) as *mut u16;
                if p.is_null() {
                    GlobalFree(h);
                    false
                } else {
                    std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                    GlobalUnlock(h);
                    // the clipboard owns the memory once this succeeds
                    if SetClipboardData(CF_UNICODETEXT, h).is_null() {
                        GlobalFree(h);
                        false
                    } else {
                        true
                    }
                }
            }
        };
        unsafe { CloseClipboard() };
        ok
    }
}
