//! core/mirror.py: DLSS 5 on any window (EXPERIMENTAL, 3.0), the
//! direct-present mirror.
//!
//! dlss5-mirror.exe (src/mirror) lays a borderless, click-through window
//! exactly over a chosen window or monitor and shows what is under it
//! through its own swap chain; the feeder route installed beside it runs
//! the neural pass over that. It shares the GPU with what it mirrors, and
//! behind a running game both fell to single digits on an RTX 4060 Ti, so
//! start() refuses while a game runs. Never picked automatically.
#![allow(clippy::result_large_err)]

use std::path::PathBuf;
use std::sync::Mutex;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::fs as pyfs;
use dlss5_core::py::json::{self as pyjson, J};
use dlss5_core::py::path as pp;
use dlss5_games::Game;

pub const HELPER: &str = "dlss5-mirror.exe";
pub const HELPER_LOG: &str = "dlss5-mirror.log";
pub const DIR_NAME: &str = "mirror";
pub const ROUTE: &str = "feeder";
/// the install record the feeder route leaves
pub const RECORD: &str = "dlss5-autopilot.json";
pub const HOTKEY: &str = "Ctrl+Alt+Shift+M";
pub const LABEL: &str = "DLSS 5 on any window (experimental)";
pub const BLURB: &str = "Runs DLSS 5 over another window or a whole monitor through a click-through copy of it. It \
shares the graphics card with what it shows, so it is refused while a game is running - games take their own \
install. Ctrl+Alt+Shift+M closes it.";
/// The same prefixes as video.list_screens(), so the video page's picker
/// feeds this unchanged.
pub const SCREEN_PREFIX: &str = "screen ";
pub const WINDOW_PREFIX: &str = "window: ";
/// A process running out of one of these is a game (lower case,
/// backslashes); Epic's launcher lives inside its folder and is taken back out.
pub const GAME_DIR_MARKS: [&str; 9] = [
    "\\steamapps\\common\\", "\\epic games\\", "\\gog galaxy\\games\\",
    "\\xboxgames\\", "\\ubisoft game launcher\\games\\", "\\ea games\\",
    "\\riot games\\", "\\battle.net\\games\\", "\\amazon games\\library\\",
];
/// ...and the tools that live in a store's library and run beside a game all
/// day: Wallpaper Engine, Lossless Scaling, SteamVR, Steam's redistributables.
/// Each of them blocked the mirror for as long as it ran (3.0 gate).
pub const NOT_GAME_MARKS: [&str; 7] = [
    "\\epic games\\launcher\\", "\\epic games\\epic online services\\", "\\riot games\\riot client\\",
    "\\steamapps\\common\\wallpaper_engine\\", "\\steamapps\\common\\lossless scaling\\",
    "\\steamapps\\common\\steamvr\\", "\\steamapps\\common\\steamworks shared\\",
];

static HELPER_BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/dlss5-mirror.exe"));

/// Where the built helper is read from: None is the copy this build carries
/// (embedded from src/mirror/out). A test points it at a folder.
pub static HELPER_DIR: Mutex<Option<String>> = Mutex::new(None);

fn err(msg: impl Into<String>) -> PyErr {
    PyErr::new("MirrorError", msg)
}

/// The mirror's own folder: beside the tool's log, never a game's.
pub fn default_dir() -> String {
    let log = dlss5_core::log::path();
    let parent = log.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    pp::pjoin(&parent.to_string_lossy(), DIR_NAME)
}

fn norm(p: &str) -> String {
    dlss5_core::py::lower(&p.replace('/', "\\"))
}

fn under(path: &str, folder: &str) -> bool {
    let f = norm(folder);
    let f = f.trim_end_matches('\\');
    !f.is_empty() && norm(path).starts_with(&format!("{f}\\"))
}

/// The name of the first process that is a game, or "". `procs` is
/// [(name, image path, has a visible window)]: a process with no window of
/// its own (an updater, an anti-cheat service, a crash handler) is not a
/// game being played. `installs` the folders this tool set up, `exclude`
/// the folders that are not games although an install went into them.
pub fn game_running(procs: &[(String, String, bool)], installs: &[String], exclude: &[String]) -> String {
    for (name, path, shown) in procs {
        if !*shown {
            continue;
        }
        if path.is_empty() || exclude.iter().any(|x| under(path, x)) {
            continue;
        }
        let low = norm(path);
        if installs.iter().any(|d| under(path, d)) {
            return name.clone();
        }
        if GAME_DIR_MARKS.iter().any(|m| low.contains(m)) && !NOT_GAME_MARKS.iter().any(|m| low.contains(m)) {
            return name.clone();
        }
    }
    String::new()
}

/// What start() says when a game is running.
pub fn refusal(name: &str) -> String {
    format!(
        "{name} is running. The mirror shares the graphics card with it and both slow to a crawl (an RTX 4060 Ti \
fell to single-digit frame rates) - close the game first, or install DLSS 5 into the game itself."
    )
}

/// The helper's arguments for one target: a video.list_screens() entry
/// ("screen 2", "window: Title") or a window title. `monitors` are
/// (left, top, right, bottom) in that list's order, `windows` (title, hwnd)
/// as the list found them. A bare title is the exact one first, then the
/// one title that contains it (any case).
pub fn target_args(target: &str, monitors: &[(i32, i32, i32, i32)], windows: &[(String, isize)]) -> PyResult<Vec<String>> {
    let t = dlss5_core::py::strip(target);
    if t.is_empty() {
        return Err(err("name a window or a screen to run DLSS 5 on"));
    }
    if dlss5_core::py::lower(t).starts_with(SCREEN_PREFIX) {
        let n = dlss5_core::py::strip(&t[SCREEN_PREFIX.len()..]);
        let ok = !n.is_empty() && n.len() <= 3 && n.bytes().all(|b| b.is_ascii_digit());
        let i: usize = if ok { n.parse().unwrap_or(0) } else { 0 };
        if !ok || i < 1 || i > monitors.len() {
            return Err(err(format!("there is no {t} - this PC has {}", monitors.len())));
        }
        let (l, tp, r, b) = monitors[i - 1];
        return Ok(vec!["--rect".into(), format!("{l},{tp},{r},{b}")]);
    }
    let t = t.strip_prefix(WINDOW_PREFIX).unwrap_or(t);
    if let Some((_, h)) = windows.iter().find(|(title, _)| title == t) {
        return Ok(vec!["--window".into(), h.to_string()]);
    }
    let low = dlss5_core::py::lower(t);
    let hits: Vec<&(String, isize)> =
        windows.iter().filter(|(title, _)| dlss5_core::py::lower(title).contains(&low)).collect();
    if hits.len() == 1 {
        return Ok(vec!["--window".into(), hits[0].1.to_string()]);
    }
    let pool: Vec<&(String, isize)> = if hits.is_empty() { windows.iter().collect() } else { hits.clone() };
    let names: Vec<String> = pool.iter().take(8).map(|(title, _)| format!("'{title}'")).collect();
    let names = if names.is_empty() { "none".to_string() } else { names.join(", ") };
    if !hits.is_empty() {
        return Err(err(format!("several windows match '{t}': {names} - give more of the title")));
    }
    Err(err(format!("no window is called '{t}' - open ones: {names}")))
}

/// The helper and a finished feeder install are both in `folder`.
pub fn ready(folder: &str) -> bool {
    let d = pp::pathlib_str(folder);
    if !pyfs::is_file(&pp::pjoin(&d, HELPER)).unwrap_or(false) {
        return false;
    }
    let Ok(raw) = pyfs::read_bytes(&pp::pjoin(&d, RECORD)) else { return false };
    let Ok(text) = String::from_utf8(raw) else { return false };
    match pyjson::loads(&text) {
        Ok(J::Dict(rec)) => {
            matches!(rec.get_str("complete"), Some(J::Bool(true)))
                && matches!(rec.get_str("path"), Some(J::Str(p)) if p == ROUTE)
        }
        _ => false,
    }
}

/// The built helper's bytes, or None when this build carries none.
pub fn helper_source() -> Option<Vec<u8>> {
    let dir = HELPER_DIR.lock().unwrap().clone();
    match dir {
        Some(d) => {
            let p = pp::pjoin(&pp::pathlib_str(&d), HELPER);
            std::fs::read(p).ok().filter(|b| !b.is_empty())
        }
        None => (!HELPER_BYTES.is_empty()).then(|| HELPER_BYTES.to_vec()),
    }
}

pub fn as_game(folder: &str) -> PyResult<Game> {
    let mut g = dlss5_games::games::manual(&pp::pjoin(&pp::pathlib_str(folder), HELPER))?;
    g.name = dlss5_games::Name::s(LABEL);
    g.kind = J::s("video");
    g.source = J::s("Video");
    Ok(g)
}

/// The helper in `folder` (copied when missing or different), as a Game the
/// feeder route installs into. Nothing is written anywhere else.
pub fn prepare(folder: &str, say: &mut dyn FnMut(&str)) -> PyResult<Game> {
    let Some(data) = helper_source() else {
        return Err(err(format!("this build carries no {HELPER} (src/mirror was never built)")));
    };
    let d = pp::pathlib_str(folder);
    pyfs::mkdirs(&d)?;
    let dst = pp::pjoin(&d, HELPER);
    let same = pyfs::is_file(&dst)? && pyfs::read_bytes(&dst)? == data;
    if !same {
        pyfs::write_bytes(&dst, &data)?;
        say(&format!("      {HELPER} -> {d}"));
    }
    as_game(&d)
}

fn excluded() -> Vec<String> {
    let mut out = vec![default_dir()];
    let v = dlss5_prefs::get(dlss5_video::PREF_KEY, J::Null).unwrap_or(J::Null);
    out.push(match v {
        J::Str(s) if !s.is_empty() => s,
        _ => dlss5_video::default_dir(),
    });
    out
}

/// The game running on this PC right now, or "".
/// The processes with a visible top-level window; None when the list cannot
/// be read (every process then counts as having one).
#[cfg(windows)]
pub fn windowed_pids() -> Option<std::collections::HashSet<u32>> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible};
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let out = &mut *(lp as *mut std::collections::HashSet<u32>);
        if IsWindowVisible(h) != 0 {
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(h, &mut pid);
            out.insert(pid);
        }
        1
    }
    let mut out = std::collections::HashSet::new();
    let ok = unsafe { EnumWindows(Some(each), &mut out as *mut _ as LPARAM) };
    (ok != 0).then_some(out)
}

#[cfg(not(windows))]
pub fn windowed_pids() -> Option<std::collections::HashSet<u32>> {
    None
}

pub fn running_game() -> String {
    let shown = windowed_pids();
    let procs: Vec<(String, String, bool)> = dlss5_watch::procs()
        .into_iter()
        .map(|p| {
            let w = shown.as_ref().map(|s| s.contains(&p.pid)).unwrap_or(true);
            (p.name, p.path, w)
        })
        .collect();
    let Ok(installs) = dlss5_prefs::installs() else { return String::new() };
    game_running(&procs, &installs, &excluded())
}

/// What can be mirrored: video.list_screens()'s entries.
pub fn targets() -> Vec<String> {
    dlss5_video::Video::real().list_screens()
}

/// Start the helper on `target`; its pid. Err(MirrorError) when a game is
/// running, the target is not found, or the folder is not ready.
pub fn start(folder: &str, target: &str) -> PyResult<u32> {
    let name = running_game();
    if !name.is_empty() {
        return Err(err(refusal(&name)));
    }
    let d = pp::pathlib_str(folder);
    if !ready(&d) {
        return Err(err(format!("the mirror is not installed in {d} yet - install it first")));
    }
    let v = dlss5_video::Video::real();
    v.list_screens(); // fills the title -> window map
    let args = target_args(target, &v.monitors(), &v.windows_by_title())?;
    let mut cmd = vec![pp::pjoin(&d, HELPER)];
    cmd.extend(args);
    cmd.push("--log".into());
    cmd.push(pp::pjoin(&d, HELPER_LOG));
    dlss5_core::log::write(&format!("mirror: {}", cmd.join(" ")), "info");
    let opts = dlss5_child::Opts { cwd: Some(d), ..Default::default() };
    let p = dlss5_child::popen(&cmd, &opts)?;
    Ok(p.child.id())
}
