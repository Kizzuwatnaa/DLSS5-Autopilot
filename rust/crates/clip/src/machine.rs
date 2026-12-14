//! core/clip.py's machine half: find ffmpeg, find the game's window, press
//! the effect toggle while ffmpeg records, and the request file the in-game
//! tab writes. record() and poll() are what the game page's "record a
//! clip" and the watcher's in-game request call (the backend's clip.record
//! and WatchCore::clip_poll).

#![allow(clippy::result_large_err)]

use std::io::{BufRead, BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering as AO};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::J;
use dlss5_core::py::path as pp;

use crate::*;

/// CREATE_NO_WINDOW
const NO_WINDOW: u32 = 0x0800_0000;

fn clip_err(msg: impl Into<String>) -> PyErr {
    PyErr::new("ClipError", msg.into())
}

/// The video player's tools/ffmpeg.exe (set up or default folder), else PATH.
pub fn find_ffmpeg() -> Option<String> {
    let set = match dlss5_prefs::get(dlss5_video::PREF_KEY, J::Null) {
        Ok(J::Str(s)) => s,
        _ => String::new(),
    };
    for d in [set, dlss5_video::default_dir()] {
        if !d.is_empty() {
            let p = pp::pjoin(&dlss5_video::tools_dir(&d), dlss5_video::FFMPEG);
            if std::fs::metadata(&p).map(|m| m.is_file()).unwrap_or(false) {
                return Some(p);
            }
        }
    }
    dlss5_core::py::subprocess::which("ffmpeg")
}

fn works(ff: &str, args: &[&str]) -> bool {
    let mut cmd: Vec<String> = [ff, "-hide_banner", "-nostdin", "-v", "error"].iter().map(|s| s.to_string()).collect();
    cmd.extend(args.iter().map(|s| s.to_string()));
    cmd.extend(["-frames:v", "1", "-f", "null", "-"].iter().map(|s| s.to_string()));
    let opts = dlss5_child::Opts { creationflags: NO_WINDOW, ..Default::default() };
    matches!(dlss5_child::run(&cmd, &opts, None, true, Some(15.0), false), Ok(c) if c.returncode == 0)
}

/// The encoder list names NVENC on every build; only an encode proves a GPU.
pub fn can_nvenc(ff: &str) -> bool {
    works(ff, &["-f", "lavfi", "-i", "color=c=black:s=256x256:d=0.1", "-c:v", "h264_nvenc"])
}

pub fn can_dda(ff: &str, output_idx: i64) -> bool {
    let src = format!("ddagrab=output_idx={output_idx},hwdownload,format=bgra");
    works(ff, &["-f", "lavfi", "-i", &src])
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClientRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
    };

    pub fn image(pid: u32) -> String {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return String::new();
            }
            let mut buf = vec![0u16; 1024];
            let mut n: u32 = 1024;
            let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n);
            CloseHandle(h);
            if ok == 0 {
                return String::new();
            }
            String::from_utf16_lossy(&buf[..n as usize])
        }
    }

    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let out = &mut *(lp as *mut Vec<isize>);
        out.push(h as isize);
        1
    }

    pub fn windows() -> Vec<isize> {
        let mut out: Vec<isize> = Vec::new();
        unsafe { EnumWindows(Some(each), &mut out as *mut _ as LPARAM) };
        out
    }

    /// (visible and not minimised, pid, client area)
    pub fn about(h: isize) -> (bool, u32, i64) {
        let hw = h as HWND;
        unsafe {
            if IsWindowVisible(hw) == 0 || IsIconic(hw) != 0 {
                return (false, 0, 0);
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hw, &mut pid);
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(hw, &mut r);
            (true, pid, (r.right - r.left) as i64 * (r.bottom - r.top) as i64)
        }
    }

    pub fn client_rect(h: isize) -> (i64, i64, i64, i64) {
        let hw = h as HWND;
        unsafe {
            let mut r: RECT = std::mem::zeroed();
            let mut p = POINT { x: 0, y: 0 };
            GetClientRect(hw, &mut r);
            ClientToScreen(hw, &mut p);
            (p.x as i64, p.y as i64, (p.x + r.right) as i64, (p.y + r.bottom) as i64)
        }
    }

    pub fn foreground(h: isize) {
        unsafe { SetForegroundWindow(h as HWND) };
    }

    pub fn key(code: u16, up: bool) {
        unsafe {
            let ki = KEYBDINPUT {
                wVk: code,
                wScan: MapVirtualKeyW(code as u32, 0) as u16,
                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 as KEYBD_EVENT_FLAGS },
                time: 0,
                dwExtraInfo: 0,
            };
            let i = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } };
            SendInput(1, &i, std::mem::size_of::<INPUT>() as i32);
        }
    }
}

/// The biggest visible window of a process running from `target` (an exe,
/// or any exe inside a folder).
#[cfg(windows)]
pub fn find_window(target: &str) -> Option<isize> {
    let is_exe = pp::suffix(&pp::name(target)).to_lowercase() == ".exe";
    let want = pp::normcase(&pp::abspath(target));
    let under = format!("{}\\", want.trim_end_matches('\\'));
    let mut best: Option<(isize, i64)> = None;
    for h in win::windows() {
        let (shown, pid, area) = win::about(h);
        if !shown {
            continue;
        }
        let img = pp::normcase(&win::image(pid));
        if !img.is_empty() && (if is_exe { img == want } else { img.starts_with(&under) }) && area >= 320 * 200 && best.map(|b| area > b.1).unwrap_or(true) {
            best = Some((h, area));
        }
    }
    best.map(|b| b.0)
}

#[cfg(not(windows))]
pub fn find_window(_target: &str) -> Option<isize> {
    None
}

/// The key (with its modifiers) down and up through SendInput: ReShade sees
/// it in the foreground window's own input, like a real press.
pub fn press(k: Key) {
    let (vk, ctrl, shift, alt) = k;
    let mods: Vec<u16> = [(0x11u16, ctrl), (0x10, shift), (0x12, alt)].iter().filter(|m| m.1).map(|m| m.0).collect();
    let mut seq: Vec<(u16, bool)> = mods.iter().map(|m| (*m, false)).collect();
    seq.push((vk as u16, false));
    seq.push((vk as u16, true));
    seq.extend(mods.iter().rev().map(|m| (*m, true)));
    for (code, up) in seq {
        #[cfg(windows)]
        win::key(code, up);
        #[cfg(not(windows))]
        let _ = (code, up);
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn now_s() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn game_dir_of(target: &str) -> (String, bool) {
    let t = pp::pathlib_str(target);
    let is_exe = pp::suffix(&pp::name(&t)).to_lowercase() == ".exe";
    (if is_exe { pp::parent(&t) } else { t }, is_exe)
}

/// Record a clip of the game at `target` (its exe or folder): effect on,
/// off, on. Returns the MP4's path. ClipError or ValueError otherwise.
///
/// The game should be running with DLSS 5 on; its window is brought to the
/// front, because ReShade only sees keys sent to the foreground window.
pub fn record(target: &str, seconds: f64, videos: Option<&str>, say: &mut dyn FnMut(&str)) -> PyResult<String> {
    let target = pp::pathlib_str(target);
    let (game_dir, is_exe) = game_dir_of(&target);
    let at = toggles(seconds).map_err(|c| {
        PyErr::new(c, format!("seconds must be between {} and {}", MIN_SECONDS as i64, MAX_SECONDS as i64))
    })?;
    let key = read_effect_key(&game_dir);
    if key.0 == 0 {
        return Err(clip_err(NOT_BOUND));
    }
    let Some(ff) = find_ffmpeg() else { return Err(clip_err(NO_FFMPEG)) };
    let mons: Vec<Rect> =
        dlss5_video::Video::real().monitors().iter().map(|m| (m.0 as i64, m.1 as i64, m.2 as i64, m.3 as i64)).collect();
    let hwnd = find_window(&target);
    #[cfg(windows)]
    if let Some(h) = hwnd {
        win::foreground(h);
        std::thread::sleep(Duration::from_millis(300));
    }
    if hwnd.is_none() {
        say("no window of the game found - recording the whole main screen");
    }
    let rect = |h: isize| -> Rect {
        #[cfg(windows)]
        {
            win::client_rect(h)
        }
        #[cfg(not(windows))]
        {
            let _ = h;
            (0, 0, 0, 0)
        }
    };
    let mut plan = None;
    let mut idx = 0;
    if let Some(h) = hwnd {
        plan = region_for(rect(h), &mons, false);
        idx = plan.map(|p| p.0).unwrap_or(0);
    }
    let dda = can_dda(&ff, idx);
    if !dda {
        if let Some(h) = hwnd {
            plan = region_for(rect(h), &mons, true);
        }
    }
    let nvenc = can_nvenc(&ff);
    say(&format!(
        "capture: {}, {}",
        if dda { "Desktop Duplication" } else { "GDI" },
        if nvenc { "NVENC" } else { "libx264" }
    ));
    let videos = match videos {
        Some(v) => v.to_string(),
        None => pp::pjoin(&pp::home().to_string_lossy(), "Videos"),
    };
    let name = if is_exe { pp::stem_of(&pp::name(&target)) } else { pp::name(&game_dir) };
    let out = out_path(&videos, &name, now_s() as i64).map_err(|c| PyErr::new(c, "time out of range"))?;
    std::fs::create_dir_all(pp::parent(&out)).map_err(|e| PyErr::io(&e, Some(std::path::Path::new(&pp::parent(&out)))))?;
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let o = Opts {
        dda,
        nvenc,
        output_idx: plan.map(|p| p.0).unwrap_or(0),
        region: plan.map(|p| p.1),
        font: font_arg(&windir),
    };
    let cmd = ffmpeg_command(&ff, &out, seconds, &o).map_err(|c| PyErr::new(c, ""))?;
    let opts = dlss5_child::Opts {
        creationflags: NO_WINDOW,
        stdout: dlss5_child::Io::Pipe,
        stderr: dlss5_child::Io::Pipe,
        ..Default::default()
    };
    let mut p = dlss5_child::popen(&cmd, &opts)?;
    let pid = p.child.id();
    // threading.Timer(seconds + 30, p.kill)
    let done = Arc::new(AtomicBool::new(false));
    {
        let done = done.clone();
        let limit = Duration::from_secs_f64(seconds.max(0.0) + 30.0);
        std::thread::spawn(move || {
            let t0 = std::time::Instant::now();
            while t0.elapsed() < limit {
                if done.load(AO::SeqCst) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            if !done.load(AO::SeqCst) {
                let _ = std::process::Command::new("taskkill")
                    .args(["/PID", &pid.to_string(), "/F"])
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn();
            }
        });
    }
    let err: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let reader = p.child.stderr.take().map(|mut se| {
        let err = err.clone();
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = se.read_to_end(&mut b);
            err.lock().unwrap_or_else(|e| e.into_inner()).extend(b);
        })
    });
    let mut pressed = 0usize;
    if let Some(so) = p.child.stdout.take() {
        for line in BufReader::new(so).lines() {
            let Ok(line) = line else { break };
            if let Some(t) = progress_time(&line) {
                if pressed < at.len() && t >= at[pressed] {
                    press(key);
                    pressed += 1;
                }
            }
        }
    }
    let status = p.child.wait();
    done.store(true, AO::SeqCst);
    // never leave the game with its effects off
    if pressed % 2 == 1 {
        press(key);
    }
    if let Some(r) = reader {
        let _ = r.join();
    }
    let code = status.ok().and_then(|s| s.code()).map(|c| c as i64).unwrap_or(-1);
    if code != 0 || !std::fs::metadata(&out).map(|m| m.is_file()).unwrap_or(false) {
        let e = String::from_utf8_lossy(&err.lock().unwrap_or_else(|e| e.into_inner())).to_string();
        let tail = dlss5_core::py::splitlines(dlss5_core::py::strip(&e)).last().map(|s| s.to_string()).unwrap_or_else(|| format!("exit code {code}"));
        return Err(clip_err(format!("ffmpeg stopped: {tail}")));
    }
    if pressed < at.len() {
        say("the clip ended before the effect was switched - it shows one state only");
    }
    say(&format!("clip -> {out}"));
    Ok(out)
}

/// Read and remove the request file in `game_dir`; its clip length or None.
/// Removed whatever it says, so a bad or stale request is not read again on
/// every poll; a file that cannot be removed yet is left for the next poll.
pub fn take_request(game_dir: &str, now: Option<i64>) -> Option<f64> {
    let p = pp::pjoin(&pp::pathlib_str(game_dir), REQUEST);
    let raw = std::fs::read(&p).ok()?;
    std::fs::remove_file(&p).ok()?;
    let text = dlss5_core::py::text::decode_replace(&raw);
    parse_request(&text, now.unwrap_or_else(|| now_s() as i64))
}

/// The watcher's one step: when the game at `target` (exe or folder) has
/// asked for a clip, record it and return the MP4's path; None otherwise.
/// record() blocks for the clip's length: call it off the window's thread.
pub fn poll(target: &str, say: &mut dyn FnMut(&str)) -> PyResult<Option<String>> {
    let (game_dir, _) = game_dir_of(target);
    let Some(seconds) = take_request(&game_dir, None) else { return Ok(None) };
    record(target, seconds, None, say).map(Some)
}
