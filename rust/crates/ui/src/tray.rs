//! The notification-area icon (core/ui/tray.py), with nothing but Windows'
//! own API.
//!
//! Its own thread runs a hidden message-only window of class
//! "dlss5AutopilotTray" and a message loop, because Shell_NotifyIconW talks
//! to a window procedure. Clicks and menu choices go to the controller
//! thread as `Msg::Tray("open" | "quit")` - the same event names tray.py
//! handed the app. Balloons are the system's own notifications: they appear
//! over a full-screen game the way any other does, and focus assist decides
//! when.
//!
//! A message-only window cannot be the foreground window, and a popup menu
//! whose owner is not in front never closes on a click elsewhere. The
//! right-click menu is therefore owned by a hidden top-level window made for
//! that one menu and destroyed after it.
//!
//! The second-copy check (app.py's already_open) finds this window with
//! `FindWindowExW(HWND_MESSAGE, 0, "dlss5AutopilotTray", 0)`: FindWindowW
//! never sees message-only windows. It posts `WM_TRAY` with lparam
//! `WM_LBUTTONUP`, which opens the window as a click on the icon does.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, GetSystemMetrics,
    LoadIconW, PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow, TrackPopupMenu,
    TranslateMessage, HICON, HWND_MESSAGE, IDI_APPLICATION, LR_DEFAULTCOLOR, MF_SEPARATOR, MF_STRING, MSG,
    SM_CXSMICON, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_CLOSE, WM_DESTROY, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP,
    WM_USER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// The icon's callback message (tray.py's WM_TRAY).
pub const WM_TRAY: u32 = WM_USER + 20;
pub const CLASS: &str = "dlss5AutopilotTray";
/// (command id, label); id 0 is a rule
/// The words are i18n keys, read when the menu opens.
const MENU: [(usize, &str); 3] = [(1, "tray.open"), (0, ""), (2, "tray.quit")];

/// What the controller passes as the tooltip, stored English.
pub const TIP: &str = "DLSS 5 Autopilot - watching your games";

/// tray.tip_text: the tooltip in the window's language - the controller's
/// own English sentence is swapped for its key, anything else shown as it came.
pub fn tip_text(tip: &str) -> String {
    if tip == TIP {
        dlss5_i18n::t("tray.tip", &[])
    } else {
        tip.to_string()
    }
}

/// the message-only window while the icon is up, 0 otherwise
static HWND_NOW: AtomicIsize = AtomicIsize::new(0);
/// the thread is between its start and the end of its loop
static RUNNING: AtomicBool = AtomicBool::new(false);
/// Shell_NotifyIconW (or the window) refused once in this run
static FAILED: AtomicBool = AtomicBool::new(false);
type OnEvent = Box<dyn Fn(&str) + Send>;
static ON_EVENT: Mutex<Option<OnEvent>> = Mutex::new(None);
/// show() is one at a time: two threads must not both start a loop
static STARTING: Mutex<()> = Mutex::new(());

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `s` into a fixed WCHAR array, cut to fit with its terminating zero and
/// never inside a surrogate pair (Python cut by code points: title[:63]).
fn put(dst: &mut [u16], s: &str) {
    let mut n = 0;
    for ch in s.chars() {
        let mut b = [0u16; 2];
        let enc = ch.encode_utf16(&mut b);
        if n + enc.len() > dst.len() - 1 {
            break;
        }
        dst[n..n + enc.len()].copy_from_slice(enc);
        n += enc.len();
    }
    dst[n] = 0;
}

fn nid(hwnd: HWND, flags: u32) -> NOTIFYICONDATAW {
    // SAFETY: a plain C struct; all-zero is its documented empty value
    let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = 1;
    d.uFlags = flags;
    d
}

fn emit(ev: &str) {
    if let Some(f) = ON_EVENT.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        f(ev);
    }
}

/// The tool's icon at the small-icon size, from the .ico the exe carries
/// (PNG entries; CreateIconFromResourceEx reads them since Vista).
fn load_icon() -> (HICON, bool) {
    let ico = crate::win::ICON_ICO;
    // SAFETY: plain Win32 calls on bytes we own
    unsafe {
        let cx = GetSystemMetrics(SM_CXSMICON).max(16);
        let n = if ico.len() >= 6 { u16::from_le_bytes([ico[4], ico[5]]) as usize } else { 0 };
        let mut best: Option<(i32, usize, usize)> = None; // (size, offset, len)
        for i in 0..n {
            let e = 6 + 16 * i;
            if e + 16 > ico.len() {
                break;
            }
            let w = if ico[e] == 0 { 256 } else { ico[e] as i32 };
            let len = u32::from_le_bytes([ico[e + 8], ico[e + 9], ico[e + 10], ico[e + 11]]) as usize;
            let off = u32::from_le_bytes([ico[e + 12], ico[e + 13], ico[e + 14], ico[e + 15]]) as usize;
            if off + len > ico.len() || len == 0 {
                continue;
            }
            // the smallest entry at least as big as the icon, else the largest
            let better = match best {
                None => true,
                Some((bw, _, _)) => (w >= cx && (bw < cx || w < bw)) || (bw < cx && w > bw),
            };
            if better {
                best = Some((w, off, len));
            }
        }
        if let Some((_, off, len)) = best {
            let h = CreateIconFromResourceEx(ico[off..].as_ptr(), len as u32, 1, 0x0003_0000, cx, cx, LR_DEFAULTCOLOR);
            if !h.is_null() {
                return (h, true);
            }
        }
        (LoadIconW(std::ptr::null_mut(), IDI_APPLICATION), false)
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let main = HWND_NOW.load(Ordering::SeqCst) as HWND;
    match msg {
        WM_TRAY => {
            let ev = (lparam as usize & 0xFFFF) as u32;
            if ev == WM_LBUTTONUP || ev == NIN_BALLOONUSERCLICK {
                emit("open");
            } else if ev == WM_RBUTTONUP {
                menu(hwnd);
            }
            0
        }
        WM_CLOSE if hwnd == main => {
            let d = nid(hwnd, 0);
            Shell_NotifyIconW(NIM_DELETE, &d);
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY if hwnd == main => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// The right-click menu, owned by a hidden top-level window that can come
/// to the front (see the module comment).
unsafe fn menu(main: HWND) {
    let hinst = GetModuleHandleW(std::ptr::null());
    let class = wide(CLASS);
    let empty = wide("");
    let owner = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), empty.as_ptr(), WS_POPUP, 0, 0, 0, 0,
                                std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null());
    let owner = if owner.is_null() { main } else { owner };
    let m = CreatePopupMenu();
    let labels: Vec<Vec<u16>> = MENU.iter().map(|(_, l)| wide(&if l.is_empty() { String::new() } else { dlss5_i18n::t(l, &[]) })).collect();
    for (i, (cid, _)) in MENU.iter().enumerate() {
        if *cid == 0 {
            AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
        } else {
            AppendMenuW(m, MF_STRING, *cid, labels[i].as_ptr());
        }
    }
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(owner);
    let chosen = TrackPopupMenu(m, TPM_RIGHTBUTTON | TPM_RETURNCMD, pt.x, pt.y, 0, owner, std::ptr::null());
    // the menu closes properly the next time too (KB135788)
    PostMessageW(owner, WM_NULL, 0, 0);
    DestroyMenu(m);
    if owner != main {
        DestroyWindow(owner);
    }
    match chosen {
        1 => emit("open"),
        2 => emit("quit"),
        _ => {}
    }
}

fn run(tip: String, ready: std::sync::mpsc::Sender<bool>) {
    // SAFETY: the window, its class and its loop live on this thread only
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let class = wide(CLASS);
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(proc);
        wc.hInstance = hinst;
        wc.lpszClassName = class.as_ptr();
        // a second show() in the same run finds the class registered: fine
        RegisterClassW(&wc);
        let title = wide("dlss5 tray");
        let hwnd = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE,
                                   std::ptr::null_mut(), hinst, std::ptr::null());
        if hwnd.is_null() {
            let _ = ready.send(false);
            return;
        }
        HWND_NOW.store(hwnd as isize, Ordering::SeqCst);
        let (icon, own_icon) = load_icon();
        let mut d = nid(hwnd, NIF_MESSAGE | NIF_ICON | NIF_TIP);
        d.uCallbackMessage = WM_TRAY;
        d.hIcon = icon;
        put(&mut d.szTip, &tip_text(&tip));
        let ok = Shell_NotifyIconW(NIM_ADD, &d) != 0;
        if !ok {
            HWND_NOW.store(0, Ordering::SeqCst);
            DestroyWindow(hwnd);
        }
        let _ = ready.send(ok);
        if ok {
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        HWND_NOW.store(0, Ordering::SeqCst);
        if own_icon {
            DestroyIcon(icon);
        }
    }
}

/// Start the icon (or keep the one that is up) with this handler for its
/// events. True when it is in the notification area.
fn start(tip: &str, on_event: OnEvent) -> bool {
    let _one = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    *ON_EVENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(on_event);
    if RUNNING.load(Ordering::SeqCst) && HWND_NOW.load(Ordering::SeqCst) != 0 {
        return true;
    }
    let (tx, rx) = channel();
    RUNNING.store(true, Ordering::SeqCst);
    let tip = tip.to_string();
    let spawned = std::thread::Builder::new().name("dlss5-tray".into()).spawn(move || {
        run(tip, tx);
        RUNNING.store(false, Ordering::SeqCst);
    });
    if spawned.is_err() {
        RUNNING.store(false, Ordering::SeqCst);
        FAILED.store(true, Ordering::SeqCst);
        return false;
    }
    let ok = rx.recv_timeout(Duration::from_secs(3)).unwrap_or(false) && HWND_NOW.load(Ordering::SeqCst) != 0;
    if !ok {
        FAILED.store(true, Ordering::SeqCst);
    }
    ok
}

/// Can an icon be shown: one is up, or the taskbar's notification area is
/// there and no attempt in this run was refused.
///
/// Ctl asks this (WatchView::tray_show) before the UI thread has run
/// `show`, so it is a prediction; `show`'s own answer is the fact, and a
/// window withdrawn on a prediction that turned out false must be shown
/// again by whoever called `show`.
pub fn available() -> bool {
    if HWND_NOW.load(Ordering::SeqCst) != 0 {
        return true;
    }
    if FAILED.load(Ordering::SeqCst) {
        return false;
    }
    let tray = wide("Shell_TrayWnd");
    // SAFETY: a lookup by class name
    !unsafe { FindWindowW(tray.as_ptr(), std::ptr::null()) }.is_null()
}

/// Create the icon or keep the one that is up. Clicks and menu picks reach
/// the controller thread as `Msg::Tray("open")` / `Msg::Tray("quit")`.
pub fn show(sh: &Arc<crate::rt::Shared>, title: &str) -> bool {
    let sh = sh.clone();
    start(
        title,
        Box::new(move |ev: &str| sh.post(crate::rt::Work::CMsg(dlss5_ctl::Msg::Tray(ev.to_string())))),
    )
}

/// A balloon from the icon (the system's own notification). Nothing when
/// no icon is up.
pub fn notify(title: &str, text: &str, warn: bool) {
    let hwnd = HWND_NOW.load(Ordering::SeqCst) as HWND;
    if hwnd.is_null() {
        return;
    }
    let mut d = nid(hwnd, NIF_INFO);
    put(&mut d.szInfoTitle, title);
    put(&mut d.szInfo, text);
    d.dwInfoFlags = if warn { NIIF_WARNING } else { NIIF_INFO };
    // SAFETY: the struct is complete and lives across the call
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &d);
    }
}

/// Take the icon away; its thread ends with its window.
pub fn hide() {
    let hwnd = HWND_NOW.load(Ordering::SeqCst) as HWND;
    if !hwnd.is_null() {
        // SAFETY: posting to our own window
        unsafe {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowExW;

    #[test]
    fn put_cuts_whole_characters() {
        let mut a = [0xFFFFu16; 4];
        put(&mut a, "ab\u{1F600}c");
        assert_eq!(&a[..3], &[b'a' as u16, b'b' as u16, 0]);
        let mut b = [0xFFFFu16; 8];
        put(&mut b, "x");
        assert_eq!(&b[..2], &[b'x' as u16, 0]);
    }

    /// Shows a real icon for a moment and removes it again.
    #[test]
    fn icon_comes_and_goes_and_answers_a_click() {
        let (tx, rx) = channel::<String>();
        let tx = Mutex::new(tx);
        assert!(start("dlss5 tray test", Box::new(move |e: &str| {
            let _ = tx.lock().unwrap().send(e.to_string());
        })));
        let class = wide(CLASS);
        // what the second copy does: find it among the message-only windows
        let found = unsafe { FindWindowExW(HWND_MESSAGE, std::ptr::null_mut(), class.as_ptr(), std::ptr::null()) };
        assert!(!found.is_null());
        assert!(available());
        // a second show keeps the icon that is up
        assert!(start("again", Box::new(|_| {})));
        unsafe { PostMessageW(found, WM_TRAY, 0, WM_LBUTTONUP as isize) };
        // the handler set last answers; the first one was replaced
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        let (tx2, rx2) = channel::<String>();
        let tx2 = Mutex::new(tx2);
        *ON_EVENT.lock().unwrap() = Some(Box::new(move |e: &str| {
            let _ = tx2.lock().unwrap().send(e.to_string());
        }));
        unsafe { PostMessageW(found, WM_TRAY, 0, NIN_BALLOONUSERCLICK as isize) };
        assert_eq!(rx2.recv_timeout(Duration::from_secs(2)).unwrap(), "open");
        // no notify() here: a balloon would stay in the action centre
        hide();
        for _ in 0..100 {
            if !RUNNING.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!RUNNING.load(Ordering::SeqCst));
        assert_eq!(HWND_NOW.load(Ordering::SeqCst), 0);
        let gone = unsafe { FindWindowExW(HWND_MESSAGE, std::ptr::null_mut(), class.as_ptr(), std::ptr::null()) };
        assert!(gone.is_null());
    }
}
