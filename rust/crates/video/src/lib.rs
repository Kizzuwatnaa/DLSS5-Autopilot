//! core/video.py: a video player set up so films and YouTube go through
//! DLSS 5.
//!
//! The feeder does not care what draws the frame. A video player that
//! renders through Direct3D 11 is, to ReShade and the feed, a game with no
//! depth buffer. MPC-HC was picked because it is portable (a plain zip,
//! settings in an ini next to the exe), ships the MPC Video Renderer
//! (D3D11), and opens a YouTube URL directly when yt-dlp.exe sits beside it.
//!
//! Two things have to be put right before the normal install runs: the
//! renderer (MPC-HC starts on EVR, Direct3D 9, where the feed cannot work)
//! and the first-run "check for updates?" dialog. MPC-HC's old
//! D3DCompiler_47.dll is moved aside by the installer (SIDELINE).
//!
//! Every program start, sleep, thread and window call goes through
//! sys::Sys / sys::Desktop; the network through dlss5_net::Net.

#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain
#![allow(clippy::too_many_arguments)]

pub mod sys;

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use dlss5_child::Opts;
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::fs::{self as pyfs, mkdir};
use dlss5_core::py::ops::{float_divmod, float_of as float_j, float_str as float_s, round_int as round_f};
use dlss5_core::py::os::write_text_py;
use dlss5_core::py::path::suffix;
use dlss5_core::py::text::universal_lines;
use dlss5_core::py::int::PyInt;
use dlss5_core::py::json::{self as pyjson, J};
use dlss5_core::py::path as pp;
use dlss5_core::py::re::{Pat, Tail};
use dlss5_core::py::repr::{fixed, float_repr};
use dlss5_core::py::val;
use dlss5_games::Game;
use dlss5_net::{net as netmod, Net};
use serde_json::Value;

pub use sys::{Desktop, Handle, Proc, Rect, Sys};

pub const PLAYER: &str = "MPC-HC";
pub const PLAYER_EXE: &str = "mpc-hc64.exe";
pub const INI: &str = "mpc-hc64.ini";
pub const YTDLP: &str = "yt-dlp.exe";
// deno and ffmpeg live in a subfolder: a program started from the player
// folder itself can load ReShade's dxgi.dll (ffmpeg does, for D3D11 hardware
// decoding) and overwrite the player's logs with a no-swapchain session.
// yt-dlp.exe itself stays beside the player: MPC-HC only finds it there.
pub const TOOLS: &str = "tools";
pub const PREF_KEY: &str = "video_player_dir";

pub const MPC_API: &str = "https://api.github.com/repos/clsid2/mpc-hc/releases/latest";
pub const YTDLP_API: &str = "https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest";

// MPC-HC reads these from <exe name>.ini when that file exists next to the
// executable (portable mode). DSVidRen 14 = MPC Video Renderer (D3D11).
// AutoZoom 0: the window must stay where the tool parks it beside a screen
// capture. YDLMaxHeight 1440 keeps YouTube's streams within what one 60 fps
// neural pass copes with.
pub const SETTINGS: [(&str, &str); 5] = [
    ("DSVidRen", "14"),
    ("UpdaterAutoCheck", "0"),
    ("RememberWindowPos", "1"),
    ("AutoZoom", "0"),
    ("YDLMaxHeight", "1440"),
];

// F6 is the DLSS 5 add-on's neural-rendering toggle, Home the overlay. In
// MPC-HC 2.8.1 Home = ID_PLAY_SEEKSET, "jump to the start" - opening
// ReShade's overlay restarted the video, so that binding is taken away.
pub const TOGGLE_KEY: &str = "F6";
pub const UNBIND_COMMANDS: [(&str, &str); 1] = [("996", "Home (jump to start) - ReShade's overlay key")];

// BtbN's rolling release tagged "latest": /releases/latest returns the DATED
// autobuild, whose names carry the build hash (#75). The tag is the one to
// ask for, and its download URL resolves on its own as the fallback.
pub const FFMPEG_API: &str = "https://api.github.com/repos/BtbN/FFmpeg-Builds/releases/tags/latest";
pub const FFMPEG_ASSET: &str = "ffmpeg-master-latest-win64-gpl.zip";
pub const FFMPEG_DIRECT: &str =
    "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip";
pub const FFMPEG: &str = "ffmpeg.exe";
pub const FFPROBE: &str = "ffprobe.exe";
pub const DOWNLOADS: &str = "downloads";

// Offline processing: DaniilSokolyuk/video2dlssnr, raw RGBA frames on stdin
// neural-rendered on stdout; the NVIDIA runtimes are the ones the feeder
// install put beside the player (--dll-dir).
pub const PROCESSOR_API: &str = "https://api.github.com/repos/DaniilSokolyuk/video2dlssnr/releases/latest";
pub const PROCESSOR_ASSET: &str = "video2dlssnr_release_light.zip";
pub const PROCESSOR_LATEST: &str =
    "https://github.com/DaniilSokolyuk/video2dlssnr/releases/latest/download/video2dlssnr_release_light.zip";
pub const PROCESSOR_DIR: &str = "video2dlssnr";
pub const PROCESSOR_EXE: &str = "video2dlssnr.exe";
pub const PROCESSED: &str = "processed";
pub const STYLES: [(i64, &str); 3] = [(0, "default"), (1, "natural"), (2, "cinematic")];
pub const SCALES: [(&str, f64); 3] = [("native", 1.0), ("2x", 2.0), ("4K (3840 wide)", 0.0)];

pub const DENO_API: &str = "https://api.github.com/repos/denoland/deno/releases/latest";
pub const DENO_ASSET: &str = "deno-x86_64-pc-windows-msvc.zip";
pub const DENO: &str = "deno.exe";
pub const YTDLP_CONF: &str = "yt-dlp.conf";

// Webcam: ffmpeg reads the camera through DirectShow and hands it to the
// player as a local MPEG-TS stream over UDP.
pub const WEBCAM_PORT: i64 = 47321;
pub const WEBCAM_URL: &str = "udp://@127.0.0.1:47321";

// Screen and window capture. screen N: part of the desktop through Desktop
// Duplication (ddagrab + NVENC), the player outside the captured area (the
// other monitor, or the right of a 62% split). window: PrintWindow
// (PW_RENDERFULLCONTENT) frames piped to ffmpeg as raw BGRA - gdigrab shows
// hardware-accelerated windows as black.
pub const SCREEN_PREFIX: &str = "screen ";
pub const WINDOW_PREFIX: &str = "window: ";
pub const SPLIT: f64 = 0.62;
pub const PW_RENDERFULLCONTENT: u32 = 0x2;
pub const WINDOW_CLASS: &str = "MediaPlayerClassicW";
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const CHECKLIST: [&str; 4] = [
    "1. open the player; File > Open File, or File > Open URL with a YouTube link (yt-dlp fetches the stream, nothing is downloaded)",
    "2. F6 switches neural rendering on and off while it plays - compare for yourself",
    "3. Home opens the ReShade overlay if you want the DLSS 5 panel (the player's own Home = 'jump to start' is unbound for that reason)",
    "!  there is no depth buffer in a video, the feed runs on colour and motion only - 'depth is flat' in the log is expected here",
];

pub type Prog<'a> = Option<&'a dyn Fn(i64, &str)>;
pub type Say<'a> = Option<&'a dyn Fn(&str)>;

fn rt(msg: impl Into<String>) -> PyErr {
    PyErr::new("RuntimeError", msg)
}

fn join(a: &str, b: &str) -> String {
    pp::pjoin(a, b)
}

fn py_path(s: &str) -> String {
    pp::pathlib_str(s)
}

/// str.strip() with Python's whitespace.
fn strip(s: &str) -> &str {
    dlss5_core::py::strip(s)
}

fn chars_take(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn int_s(s: &str) -> PyResult<PyInt> {
    pyjson::int_of(&J::Str(s.to_string()))
}

/// int(done * 100 / total) if total else 0
fn pct(done: i64, total: i64) -> i64 {
    if total == 0 {
        0
    } else {
        ((done as i128 * 100) as f64 / total as f64).trunc() as i64
    }
}

fn human(n: i64) -> String {
    netmod::human(n as f64)
}

// ------------------------------------------------------------ paths

pub fn default_dir() -> String {
    join(&join(&pp::home().to_string_lossy(), "Videos"), "DLSS5 Player")
}

pub fn is_player(folder: &str) -> PyResult<bool> {
    pyfs::is_file(&join(&py_path(folder), PLAYER_EXE))
}

pub fn tools_dir(folder: &str) -> String {
    join(&py_path(folder), TOOLS)
}

pub fn has_processor(folder: &str) -> PyResult<bool> {
    let d = join(&tools_dir(folder), PROCESSOR_DIR);
    Ok(pyfs::is_file(&join(&d, PROCESSOR_EXE))? && pyfs::is_file(&join(&d, "nvngx.dll_dlssnr.dll"))?)
}

pub fn has_ffmpeg(folder: &str) -> PyResult<bool> {
    pyfs::is_file(&join(&tools_dir(folder), FFMPEG))
}

// ------------------------------------------------------------ releases

/// a.get(k, default) on an asset
fn aget<'a>(a: &'a Value, k: &str, default: &'a Value) -> PyResult<&'a Value> {
    val::get(a, k, default)
}

fn assets(data: &Value) -> PyResult<Vec<Value>> {
    let empty = Value::Array(Vec::new());
    val::iter(val::get(data, "assets", &empty)?)
}

/// (tag, url) of the newest MPC-HC x64 portable zip.
pub fn resolve_player(net: &Net) -> PyResult<(Value, Value)> {
    let data = net.json_or_html(MPC_API)?;
    let blank = Value::String(String::new());
    for a in assets(&data)? {
        let n = aget(&a, "name", &blank)?;
        let n = val::as_str(n, "lower")?;
        if n.to_lowercase().ends_with("x64.zip") {
            let q = Value::String("?".into());
            return Ok((val::get(&data, "tag_name", &q)?.clone(), val::index(&a, "browser_download_url")?.clone()));
        }
    }
    Err(rt("MPC-HC release has no x64 zip"))
}

/// (tag, url) of the newest yt-dlp.exe (64-bit).
pub fn resolve_ytdlp(net: &Net) -> PyResult<(Value, Value)> {
    let data = net.json_or_html(YTDLP_API)?;
    for a in assets(&data)? {
        if val::eq(val::get_opt(&a, "name")?, &Value::String(YTDLP.into())) {
            let q = Value::String("?".into());
            return Ok((val::get(&data, "tag_name", &q)?.clone(), val::index(&a, "browser_download_url")?.clone()));
        }
    }
    Err(rt("yt-dlp release has no yt-dlp.exe"))
}

/// next((a["browser_download_url"] for a in assets if a.get("name") == name), None)
fn asset_url(assets: &[Value], name: &str) -> PyResult<Option<Value>> {
    let want = Value::String(name.into());
    for a in assets {
        if val::eq(val::get_opt(a, "name")?, &want) {
            return Ok(Some(val::index(a, "browser_download_url")?.clone()));
        }
    }
    Ok(None)
}

// ------------------------------------------------------------ the ini

/// Write the portable settings, keeping anything the user changed.
///
/// Byte-level on purpose: MPC-HC writes the file with a UTF-8 BOM and CRLF,
/// and a text-mode rewrite on Windows turns every CRLF into CR CR LF. Each
/// rewrite then doubled the blank lines, and with enough of them MPC-HC
/// crashed the moment a URL was opened (0xc000041d in KERNELBASE, seen
/// 2026-09-02). So: read bytes, split on any line ending, drop blank lines,
/// write CRLF with the BOM kept.
pub fn write_ini(folder: &str) -> PyResult<()> {
    let p = join(&py_path(folder), INI);
    let mut raw: Vec<u8> = Vec::new();
    if pyfs::is_file(&p)? {
        raw = pyfs::read_bytes(&p).unwrap_or_default();
    }
    let bom = raw.starts_with(b"\xef\xbb\xbf");
    let text = dlss5_core::py::text::decode_replace(if bom { &raw[3..] } else { &raw });
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.split('\n').filter(|ln| !strip(ln).is_empty()).collect();
    let mut seen: Vec<&str> = Vec::new();
    let mut out: Vec<String> = Vec::new();
    let (mut in_settings, mut in_commands, mut have_section) = (false, false, false);
    let missing = |seen: &Vec<&str>, out: &mut Vec<String>| {
        for (k, v) in SETTINGS {
            if !seen.contains(&k) {
                out.push(format!("{k}={v}"));
            }
        }
    };
    for ln in lines {
        let s = strip(ln);
        if in_commands && s.starts_with("CommandMod") && s.contains('=') {
            // "CommandModN=<id> <mod> <vk> ..." - drop the key of the
            // commands that collide with the add-on / ReShade keys.
            let (key, v) = s.split_once('=').unwrap();
            let mut parts: Vec<&str> = v.split(' ').collect();
            if parts.len() >= 3 && UNBIND_COMMANDS.iter().any(|(id, _)| *id == parts[0]) && parts[2] != "0" {
                parts[2] = "0";
                out.push(format!("{key}={}", parts.join(" ")));
                continue;
            }
        }
        if s.starts_with('[') && s.ends_with(']') {
            in_commands = s.to_lowercase() == "[commands2]";
            if in_settings {
                // Leaving [Settings]: append the keys it did not have.
                missing(&seen, &mut out);
            }
            in_settings = s.to_lowercase() == "[settings]";
            have_section = have_section || in_settings;
            out.push(ln.to_string());
            continue;
        }
        if in_settings && s.contains('=') {
            let k = strip(s.split_once('=').unwrap().0);
            if k == "YDLExePath" {
                continue; // an earlier build wrote it; it breaks URLs
            }
            if let Some((k, v)) = SETTINGS.iter().find(|(x, _)| *x == k) {
                seen.push(k);
                // The renderer and the update prompt are what make this
                // work; a user-changed renderer would silently break it.
                if ["DSVidRen", "UpdaterAutoCheck", "AutoZoom"].contains(k) {
                    out.push(format!("{k}={v}"));
                    continue;
                }
            }
        }
        out.push(ln.to_string());
    }
    if in_settings {
        missing(&seen, &mut out);
    }
    if !have_section {
        out.push("[Settings]".into());
        out.extend(SETTINGS.iter().map(|(k, v)| format!("{k}={v}")));
    }
    let data = out.join("\r\n") + "\r\n";
    let mut b: Vec<u8> = if bom || raw.is_empty() { b"\xef\xbb\xbf".to_vec() } else { Vec::new() };
    b.extend_from_slice(data.as_bytes());
    pyfs::write_bytes(&p, &b)
}

// ------------------------------------------------------------ the player

fn dl(net: &Net, url: &str, fname: &str, prog: Prog) -> PyResult<String> {
    let mut p = |done: i64, total: i64| {
        if let Some(f) = prog {
            let extra = if total != 0 { format!(" / {}", human(total)) } else { String::new() };
            f(pct(done, total), &format!("{fname} - {}{extra}", human(done)));
        }
    };
    Ok(net.download(url, fname, Some(&mut p), false, 4)?.to_string_lossy().into_owned())
}

fn say_of<'a>(on_log: Say<'a>) -> impl Fn(&str) + 'a {
    move |s: &str| {
        if let Some(f) = on_log {
            f(s)
        }
    }
}

/// `with zf.open(n) as src, open(dst, "wb") as out: out.write(src.read())`:
/// the member's header is checked, then dst is created, then the data is
/// inflated - a bad CRC leaves an empty dst, as Python does.
fn write_member(z: &mut dlss5_core::py::zip::ZipFile, n: &str, dst: &str) -> PyResult<()> {
    let info = z.getinfo(n)?;
    let raw = z.open_member(&info, &dlss5_core::py::repr::repr_str(n))?;
    pyfs::write_bytes(dst, b"")?;
    let mut v = Vec::new();
    dlss5_core::py::zip::ZipFile::inflate(&info, &raw, &mut v)?;
    pyfs::write_bytes(dst, &v)
}

/// Put a ready-to-use player in `folder` and return it as a Game.
///
/// Everything lands inside `folder`; nothing is written anywhere else. The
/// player's own files are only extracted when they are not there yet, so a
/// second run keeps the user's playlists and settings.
pub fn prepare(net: &Net, folder: &str, on_prog: Prog, on_log: Say) -> PyResult<Game> {
    let folder = py_path(folder);
    let say = say_of(on_log);
    pyfs::mkdirs(&folder)?;
    if is_player(&folder)? {
        say(&format!("      {PLAYER} is already in {folder}"));
    } else {
        let (tag, url) = resolve_player(net)?;
        let tag = val::str_of(&tag);
        say(&format!("      {PLAYER} {tag}"));
        let z = dl(net, &val::str_of(&url), &format!("mpc-hc-{tag}-x64.zip"), on_prog)?;
        let mut zf = dlss5_core::py::zip::ZipFile::open(Path::new(&z))?;
        let names = zf.namelist();
        // The zip may or may not wrap everything in one top folder.
        let mut top = String::new();
        if let Some(first) = names.first() {
            if first.contains('/') {
                let f = format!("{}/", first.split('/').next().unwrap());
                if names.iter().all(|n| n.starts_with(&f)) {
                    top = f;
                }
            }
        }
        for n in &names {
            if n.ends_with('/') {
                continue;
            }
            let rel = if top.is_empty() { n.as_str() } else { &n[top.len()..] };
            if rel.is_empty() {
                continue;
            }
            // The only place here that keeps an archive's own folder
            // structure, so the only one where a `../` member could write
            // outside the player folder (#79).
            let dst = match netmod::inside(&folder, rel, false) {
                Ok(d) => d.to_string_lossy().into_owned(),
                Err(e) if e.isa("OutsideError") => {
                    return Err(rt(format!(
                        "The {PLAYER} archive contains a path that writes outside {folder} - refusing it. ({})",
                        e.msg
                    )))
                }
                Err(e) => return Err(e),
            };
            pyfs::mkdirs(&pp::parent(&dst))?;
            write_member(&mut zf, n, &dst)?;
        }
        say(&format!("      {} files -> {folder}", names.len()));
    }
    if !is_player(&folder)? {
        return Err(rt(format!("{PLAYER_EXE} did not appear in {folder}")));
    }
    write_ini(&folder)?;
    say("      renderer: MPC Video Renderer (D3D11); update prompt off");

    let r: PyResult<()> = (|| {
        let (tag, url) = resolve_ytdlp(net)?;
        let tag = val::str_of(&tag);
        let src = dl(net, &val::str_of(&url), &format!("yt-dlp-{tag}.exe"), on_prog)?;
        let dst = join(&folder, YTDLP);
        // An earlier build put it under tools/, where the player never looked.
        let stray = join(&tools_dir(&folder), YTDLP);
        if pyfs::is_file(&stray)? {
            pyfs::unlink(&stray)?;
        }
        if !pyfs::is_file(&dst)? || pyfs::stat_raw(&dst)?.1 != pyfs::stat_raw(&src)?.1 {
            pyfs::write_bytes(&dst, &pyfs::read_bytes(&src)?)?;
        }
        say(&format!("      yt-dlp {tag} - YouTube links open straight in the player"));
        if let Err(e) = ensure_deno(net, &folder, on_prog, on_log) {
            dlss5_core::log::write(&format!("deno: {}", e.msg), "warn");
            say(&format!("      !! deno could not be fetched ({}); YouTube may offer fewer formats", e.msg));
        }
        Ok(())
    })();
    if let Err(e) = r {
        // the player still works
        dlss5_core::log::write(&format!("yt-dlp: {}", e.msg), "warn");
        say(&format!(
            "      !! yt-dlp could not be fetched ({}); local files only until it is dropped into the folder by hand",
            e.msg
        ));
    }
    let _ = dlss5_prefs::set_(PREF_KEY, J::Str(folder.clone()));
    as_game(&folder)
}

pub fn as_game(folder: &str) -> PyResult<Game> {
    let mut g = dlss5_games::games::manual(&join(&py_path(folder), PLAYER_EXE))?;
    g.name = dlss5_games::Name::s(&format!("Video player ({PLAYER})"));
    g.kind = J::s("video");
    g.source = J::s("Video");
    Ok(g)
}

/// The player set up earlier, if it is still there.
pub fn known() -> PyResult<Option<Game>> {
    let d = dlss5_prefs::get(PREF_KEY, J::Null).map_err(|c| PyErr::new(c, ""))?;
    if !d.truthy() {
        return Ok(None);
    }
    // FIXED (video-known): a hand-edited non-string video_player_dir is no
    // player; core/ raised TypeError out of Path().
    let Some(s) = d.as_str() else { return Ok(None) };
    if is_player(s)? {
        return Ok(Some(as_game(s)?));
    }
    Ok(None)
}

// ------------------------------------------------------------ deno / ffmpeg

/// yt-dlp (2026) needs a JavaScript runtime to read YouTube's player.
///
/// Without one it warns and most formats go missing. deno goes into the
/// player's tools folder and yt-dlp.conf (read from the exe's own folder)
/// points at it, so both the player's streaming and our downloads use it.
pub fn ensure_deno(net: &Net, folder: &str, on_prog: Prog, on_log: Say) -> PyResult<Option<String>> {
    let folder = py_path(folder);
    let tools = tools_dir(&folder);
    mkdir(&tools)?;
    let dst = join(&tools, DENO);
    let say = say_of(on_log);
    if !pyfs::is_file(&dst)? {
        let data = net.json_or_html(DENO_API)?;
        let Some(url) = asset_url(&assets(&data)?, DENO_ASSET)? else { return Ok(None) };
        if !val::truthy(&url) {
            return Ok(None);
        }
        let blank = Value::String(String::new());
        let tag = val::str_of(val::get(&data, "tag_name", &blank)?);
        let mut p = |done: i64, total: i64| {
            if let Some(f) = on_prog {
                let extra = if total != 0 { format!(" / {}", human(total)) } else { String::new() };
                f(pct(done, total), &format!("{DENO_ASSET} - {}{extra}", human(done)));
            }
        };
        let z = net.download(&val::str_of(&url), &format!("deno-{tag}.zip"), Some(&mut p), false, 4)?;
        let mut zf = dlss5_core::py::zip::ZipFile::open(&z)?;
        let Some(member) = zf.namelist().into_iter().find(|n| n.ends_with("deno.exe")) else { return Ok(None) };
        write_member(&mut zf, &member, &dst)?;
        say(&format!("      deno {tag} - JavaScript runtime for yt-dlp"));
    }
    let conf = join(&folder, YTDLP_CONF); // read from yt-dlp.exe's own folder
    let stray = join(&tools, YTDLP_CONF);
    if pyfs::is_file(&stray)? {
        pyfs::unlink(&stray)?;
    }
    // yt-dlp splits the config file like a POSIX shell: backslashes escape
    // and spaces separate, so the path goes quoted with forward slashes.
    let line = format!("--js-runtimes \"deno:{}\"", dst.replace('\\', "/"));
    let cur = if pyfs::is_file(&conf)? {
        match dlss5_core::py::os::read_text_py(Path::new(&conf)) {
            Ok(t) => t,
            Err(e) if e.isa("OSError") => String::new(),
            Err(e) => return Err(e),
        }
    } else {
        String::new()
    };
    if !cur.contains(&line) {
        let mut keep: Vec<String> = dlss5_core::py::splitlines(&cur)
            .into_iter()
            .filter(|ln| !ln.starts_with("--js-runtimes"))
            .map(String::from)
            .collect();
        keep.push(line);
        write_text_py(Path::new(&conf), &(keep.join("\n") + "\n"))?;
    }
    Ok(Some(dst))
}

/// Fetch ffmpeg.exe once; yt-dlp needs it to merge video and audio.
///
/// YouTube offers no combined file any more, so every download is a merge.
/// The build is 170 MB and is fetched on the first download, not with the
/// player, so that people who only stream never pay for it.
pub fn ensure_ffmpeg(net: &Net, folder: &str, on_prog: Prog, on_log: Say) -> PyResult<String> {
    let folder = tools_dir(folder);
    mkdir(&folder)?;
    let dst = join(&folder, FFMPEG);
    if pyfs::is_file(&dst)? {
        return Ok(dst);
    }
    let say = say_of(on_log);
    let mut url: Option<Value> = None;
    let r: PyResult<()> = (|| {
        let data = net.json_or_html(FFMPEG_API)?;
        let empty = Value::Array(Vec::new());
        let list = val::iter(val::get(&data, "assets", &empty)?)?;
        url = asset_url(&list, FFMPEG_ASSET)?;
        if !url.as_ref().is_some_and(val::truthy) {
            // The exact name has moved before. Any static 64-bit Windows GPL
            // build in that release will do: not -shared (it needs its DLLs
            // beside it), not lgpl (no NVENC), not arm64.
            let blank = Value::String(String::new());
            url = None;
            for a in &list {
                let n = val::as_str(aget(a, "name", &blank)?, "lower")?.to_lowercase();
                if n.ends_with(".zip") && n.contains("win64") && n.contains("gpl") && !n.contains("lgpl") && !n.contains("shared") {
                    url = Some(val::index(a, "browser_download_url")?.clone());
                    break;
                }
            }
        }
        Ok(())
    })();
    if let Err(e) = r {
        say(&format!("      the ffmpeg release listing did not answer ({}); using the direct download", e.msg));
    }
    let url = match url {
        Some(u) if val::truthy(&u) => val::str_of(&u),
        _ => FFMPEG_DIRECT.to_string(),
    };
    let mut p = |done: i64, total: i64| {
        if let Some(f) = on_prog {
            let extra = if total != 0 { format!(" / {}", human(total)) } else { String::new() };
            f(pct(done, total), &format!("{FFMPEG_ASSET} - {}{extra}", human(done)));
        }
    };
    let z = net.download(&url, FFMPEG_ASSET, Some(&mut p), false, 4)?;
    let mut zf = dlss5_core::py::zip::ZipFile::open(&z)?;
    for exe in [FFMPEG, FFPROBE] {
        let want = format!("/bin/{exe}");
        let Some(member) = zf.namelist().into_iter().find(|n| n.ends_with(&want)) else {
            return Err(rt(format!("{exe} not in the zip")));
        };
        write_member(&mut zf, &member, &join(&folder, exe))?;
    }
    say(&format!("      ffmpeg + ffprobe -> {folder}"));
    Ok(dst)
}

/// Put video2dlssnr.exe (+ its forwarder) under tools/, fetch ffmpeg too.
pub fn ensure_processor(net: &Net, folder: &str, on_prog: Prog, on_log: Say) -> PyResult<String> {
    let folder = py_path(folder);
    let say = say_of(on_log);
    let d = join(&tools_dir(&folder), PROCESSOR_DIR);
    if !has_processor(&folder)? {
        let mut url = PROCESSOR_LATEST.to_string();
        if let Ok(data) = net.json_or_html(PROCESSOR_API) {
            if let Ok(list) = assets(&data) {
                if let Ok(Some(u)) = asset_url(&list, PROCESSOR_ASSET) {
                    url = val::str_of(&u);
                }
            }
        }
        let mut p = |done: i64, total: i64| {
            if let Some(f) = on_prog {
                f(pct(done, total), &format!("{PROCESSOR_ASSET} - {}", human(done)));
            }
        };
        let z = net.download(&url, PROCESSOR_ASSET, Some(&mut p), false, 4)?;
        pyfs::mkdirs(&d)?;
        let mut zf = dlss5_core::py::zip::ZipFile::open(&z)?;
        for n in zf.namelist() {
            let base = n.rsplit('/').next().unwrap_or("").to_string();
            let low = base.to_lowercase();
            if low == PROCESSOR_EXE || low == "nvngx.dll_dlssnr.dll" {
                write_member(&mut zf, &n, &join(&d, &base))?;
            }
        }
        say(&format!("      video2dlssnr -> {d}"));
    }
    if !(has_ffmpeg(&folder)? && pyfs::is_file(&join(&tools_dir(&folder), FFPROBE))?) {
        // an older tools/ has ffmpeg without ffprobe: fetch the pair again
        match pyfs::unlink(&join(&tools_dir(&folder), FFMPEG)) {
            Err(e) if !e.isa("OSError") => return Err(e),
            _ => {}
        }
        ensure_ffmpeg(net, &folder, on_prog, on_log)?;
    }
    for dll in ["nvngx_dlssnr.dll", "nvngx_dlss.dll"] {
        if !pyfs::is_file(&join(&folder, dll))? {
            return Err(rt(format!(
                "{dll} is not beside the player - press install on the player first, the processor uses the same runtimes"
            )));
        }
    }
    Ok(join(&d, PROCESSOR_EXE))
}

// ------------------------------------------------------------ links

pub fn looks_like_url(text: Option<&str>) -> bool {
    let t = strip(text.unwrap_or("")).to_lowercase();
    (t.starts_with("http://") || t.starts_with("https://")) && !t.contains(' ') && t.chars().count() < 2048
}

/// A link sitting on the clipboard, or "". Never raises.
pub fn clipboard_url(get: impl FnOnce() -> Option<String>) -> String {
    let Some(t) = get() else { return String::new() };
    if looks_like_url(Some(&t)) {
        strip(&t).to_string()
    } else {
        String::new()
    }
}

// ------------------------------------------------------------ the state

struct State {
    webcam: Option<Box<dyn Proc>>,
    feed: Option<Arc<WindowFeed>>,
    /// title -> hwnd, from the last list_screens()
    windows_by_title: Vec<(String, isize)>,
}

/// video.py's module: the machine it acts on and its globals.
pub struct Video {
    pub sys: Arc<dyn Sys>,
    pub desk: Arc<dyn Desktop>,
    st: Mutex<State>,
    watch_gen: AtomicU64,
}

/// One ffprobe answer: (width, height, fps, frames).
pub type Probe = (PyInt, PyInt, f64, PyInt);

fn i64_of(v: &PyInt) -> PyResult<i64> {
    v.to_i64().ok_or_else(|| PyErr::new("OverflowError", "int too large"))
}

fn even(x: i64) -> i64 {
    x - x.rem_euclid(2)
}

impl Video {
    pub fn new(sys: Arc<dyn Sys>, desk: Arc<dyn Desktop>) -> Arc<Video> {
        Arc::new(Video {
            sys,
            desk,
            st: Mutex::new(State { webcam: None, feed: None, windows_by_title: Vec::new() }),
            watch_gen: AtomicU64::new(0),
        })
    }

    pub fn real() -> Arc<Video> {
        Video::new(Arc::new(sys::RealSys::default()), Arc::new(sys::RealDesktop))
    }

    fn st(&self) -> std::sync::MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn user32(&self) -> &dyn Desktop {
        self.desk.set_dpi_aware();
        &*self.desk
    }

    /// Start the player, optionally on a file or URL.
    pub fn launch(&self, folder: &str, target: &str) -> PyResult<()> {
        let folder = py_path(folder);
        let mut args = vec![join(&folder, PLAYER_EXE)];
        if !target.is_empty() {
            args.push(target.to_string());
            args.push("/play".into());
        }
        self.sys.popen(&args, &Opts { cwd: Some(folder), ..Default::default() })?;
        Ok(())
    }

    /// Open a link straight in the player (yt-dlp resolves the stream).
    pub fn play_url(&self, folder: &str, url: &str) -> PyResult<()> {
        if !looks_like_url(Some(url)) {
            return Err(PyErr::new("ValueError", "that is not a link"));
        }
        self.launch(folder, strip(url))
    }

    pub fn probe(&self, folder: &str, src: &str) -> PyResult<Probe> {
        let args: Vec<String> = [
            join(&tools_dir(folder), FFPROBE).as_str(),
            "-v", "error", "-select_streams", "v:0",
            "-show_entries", "stream=width,height,r_frame_rate,nb_frames",
            "-show_entries", "format=duration", "-of", "default=noprint_wrappers=1",
            &py_path(src),
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let r = self.sys.run_text(&args, &Opts { creationflags: CREATE_NO_WINDOW, ..Default::default() }, None, None, false)?;
        // FIXED (video-probe): core/ read ffprobe's answer with bare int()/
        // float(): nb_frames=N/A (every MKV/WebM) raised ValueError, so the
        // duration fallback was never reached; height=N/A or no height,
        // r_frame_rate=0/0, a duration of 1e400 and output the decoder
        // refused (stdout None) all escaped as tracebacks. Now: no usable
        // width or height is "ffprobe could not read the video", an
        // unreadable/zero/non-finite rate is 30 fps, an unreadable frame
        // count falls back to the duration, a non-finite one to 0.
        let out = r.stdout.unwrap_or_default();
        let mut d: Vec<(String, String)> = Vec::new();
        for line in dlss5_core::py::splitlines(&out) {
            if let Some((k, v)) = line.split_once('=') {
                match d.iter_mut().find(|(x, _)| x == k) {
                    Some(e) => e.1 = v.to_string(),
                    None => d.push((k.to_string(), v.to_string())),
                }
            }
        }
        let get = |k: &str| d.iter().find(|(x, _)| x == k).map(|(_, v)| v.as_str());
        let whole = |k: &str| -> Option<PyInt> {
            let v = int_s(get(k)?).ok()?;
            (v.cmp_i64(0) == std::cmp::Ordering::Greater).then_some(v)
        };
        let (Some(w), Some(h)) = (whole("width"), whole("height")) else {
            return Err(rt("ffprobe could not read the video"));
        };
        let mut parts: Vec<&str> = get("r_frame_rate").unwrap_or("30/1").split('/').collect();
        parts.push("1");
        let (num, den) = (parts[0], parts[1]);
        let fps = match (float_s(num), if den.is_empty() { Ok(1.0) } else { float_s(den) }) {
            (Ok(n), Ok(dd)) if dd != 0.0 => n / dd,
            _ => 0.0,
        };
        let fps = if fps.is_finite() && fps > 0.0 { fps } else { 30.0 };
        let mut frames = match get("nb_frames") {
            Some(s) if !s.is_empty() => int_s(s).unwrap_or_else(|_| PyInt::zero()),
            _ => PyInt::zero(),
        };
        if frames.cmp_i64(0) != std::cmp::Ordering::Greater {
            let dur = match get("duration") {
                Some(s) if !s.is_empty() => float_s(s).unwrap_or(0.0),
                _ => 0.0,
            };
            let x = dur * fps;
            frames = if x.is_finite() { round_f(x).unwrap_or_else(|_| PyInt::zero()) } else { PyInt::zero() };
        }
        Ok((w, h, fps, frames))
    }

    /// Neural-render a clip on disk into <folder>/processed/<name>_nr.mp4.
    ///
    /// ffmpeg decodes to raw RGBA, video2dlssnr runs DLSS SR (when scaling)
    /// and the neural pass on every frame on the GPU, ffmpeg re-encodes with
    /// NVENC and copies the audio across. Progress comes from the tool's
    /// NRPROG lines on stderr.
    pub fn process(&self, net: &Net, folder: &str, src: &str, scale: &str, style: &J, intensity: &J, on_prog: Prog, on_log: Say)
        -> PyResult<String> {
        let folder = py_path(folder);
        let src = py_path(src);
        let say = say_of(on_log);
        let prog = |p: i64, t: &str| {
            if let Some(f) = on_prog {
                f(p, t)
            }
        };
        let exe = ensure_processor(net, &folder, on_prog, on_log)?;
        let ffmpeg = join(&tools_dir(&folder), FFMPEG);
        let (in_w, in_h, fps, total) = self.probe(&folder, &src)?;
        let (iw, ih) = (i64_of(&in_w)?, i64_of(&in_h)?);
        let factor = SCALES.iter().find(|(k, _)| *k == scale).map(|(_, f)| *f).unwrap_or(1.0);
        let (mut out_w, mut out_h) = if factor == 0.0 {
            // 4K: pin the width, keep aspect
            if iw == 0 {
                return Err(PyErr::new("ZeroDivisionError", "division by zero"));
            }
            (3840, i64_of(&round_f((ih as i128 * 3840) as f64 / iw as f64)?)?)
        } else {
            (i64_of(&round_f(iw as f64 * factor)?)?, i64_of(&round_f(ih as f64 * factor)?)?)
        };
        out_w = even(out_w);
        out_h = even(out_h);
        let out_dir = join(&folder, PROCESSED);
        mkdir(&out_dir)?;
        let stem = pp::stem_of(&pp::name(&src));
        let tail = if factor == 1.0 { String::new() } else { format!("_{out_w}") };
        let dst = join(&out_dir, &format!("{stem}_nr{tail}.mp4"));
        let total_s = if total.is_zero() { "?".to_string() } else { total.to_string() };
        let style_name = match style.to_int().ok().and_then(|i| i.to_i64()) {
            Some(i) if matches!(style, J::Int(_) | J::Bool(_) | J::Float(_))
                && style.num_cmp(&J::Int(PyInt::from_i64(i))) == Some(std::cmp::Ordering::Equal) =>
            {
                STYLES.iter().find(|(k, _)| *k == i).map(|(_, v)| v.to_string()).unwrap_or_else(|| pyjson::py_str(style))
            }
            _ => pyjson::py_str(style),
        };
        say(&format!(
            "      {in_w}x{in_h} @ {} fps, {total_s} frames -> {out_w}x{out_h}, style {style_name}, intensity {}",
            fixed(fps, 2),
            pyjson::py_str(intensity)
        ));
        say(&format!("      saving as {dst}"));

        let vf = "setparams=colorspace=bt709:color_primaries=bt709:color_trc=bt709,format=rgba";
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let dec = s(&[&ffmpeg, "-v", "error", "-i", &src, "-vf", vf, "-f", "rawvideo", "-"]);
        let style_i = pyjson::int_of(style)?.to_string();
        let inten = float_repr(float_j(intensity)?);
        let mut tool = s(&[
            &exe, "--nr-video", "--nr-in", &format!("{in_w}x{in_h}"),
            "--nr-style", &style_i, "--nr-intensity", &inten,
            "--nr-ui-correction", "0", "--nr-motion", "1",
            "--dll-dir", &folder,
        ]);
        if (out_w, out_h) != (iw, ih) {
            tool.extend(s(&["--nr-width", &out_w.to_string(), "--nr-height", &out_h.to_string()]));
        }
        let enc = s(&[
            &ffmpeg, "-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgba",
            "-s", &format!("{out_w}x{out_h}"), "-r", &float_repr(fps), "-i", "-",
            "-i", &src, "-map", "0:v:0", "-map", "1:a:0?",
            "-c:v", "hevc_nvenc", "-preset", "p5", "-pix_fmt", "yuv420p",
            "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart", "-shortest",
            &dst,
        ]);
        let mut errs: Vec<String> = Vec::new();
        let tot = i64_of(&total).unwrap_or(0);
        let mut pump = |raw: &[u8]| -> bool {
            // FIXED (video-nrprog): "NRPROG 5 1.2.3" made float() raise and
            // the pump thread died, so progress stopped for the rest of the
            // clip. A count that does not read is an ordinary stderr line.
            if let Some((n, Ok(f))) = nrprog(raw) {
                let p = if tot != 0 { (n.to_f64().unwrap_or(f64::INFINITY) * 100.0 / tot as f64).trunc() as i64 } else { 0 };
                let left = if tot != 0 && f > 0.0 { (tot as f64 - n.to_f64().unwrap_or(0.0)) / f } else { 0.0 };
                let mut text = format!("frame {n}/{total_s} at {} fps", fixed(f, 1));
                if left != 0.0 {
                    let (q, r) = (float_divmod(left, 60.0).0, float_divmod(left, 60.0).1);
                    text.push_str(&format!(", {}:{:02} left", q.trunc() as i64, r.trunc() as i64));
                }
                prog(p.min(99), &text);
            } else {
                let line = dlss5_core::py::text::decode_replace(raw);
                let line = strip(&line);
                if !line.is_empty() && !line.starts_with("done:") {
                    errs.push(line.to_string());
                }
            }
            true
        };
        let (rc3, rc2, enc_err) = self.sys.pipeline(&dec, &tool, &pp::parent(&exe), &enc, CREATE_NO_WINDOW, &mut pump)?;
        let enc_err = strip(&dlss5_core::py::text::decode_replace(&enc_err)).to_string();
        // Everything video2dlssnr printed, beside the output: its environment
        // block (driver, which nvngx_dlssnr.dll, its version) is what says
        // which side failed, and the last three lines dropped it (#1042).
        let log_path = pp::with_suffix(&dst, ".log")?;
        let mut all = errs.clone();
        if !enc_err.is_empty() {
            all.push(enc_err.clone());
        }
        let _ = write_text_py(Path::new(&log_path), &(all.join("\n") + "\n"));
        if rc3 != 0 || !matches!(rc2, None | Some(0)) || !pyfs::is_file(&dst)? {
            let first: Vec<String> = errs.iter().filter(|e| e.starts_with("ERROR")).take(1).cloned().collect();
            let mut pick = first;
            pick.extend(errs.iter().skip(errs.len().saturating_sub(2)).cloned());
            pick.push(enc_err);
            let pick: Vec<String> = pick.iter().skip(pick.len().saturating_sub(3)).cloned().collect();
            let joined = pick.join(" | ");
            let body = if joined.is_empty() { "no output written".to_string() } else { joined };
            return Err(rt(format!("processing failed: {body} (full output: {})", pp::name(&log_path))));
        }
        prog(100, &pp::name(&dst));
        Ok(dst)
    }

    /// Save a link as a file in <folder>/downloads and return the path.
    ///
    /// yt-dlp does the work; its progress lines are turned into the tool's
    /// progress bar. The file is then opened in the player by the caller.
    pub fn download(&self, folder: &str, url: &str, on_prog: Prog, on_log: Say, full_quality: bool) -> PyResult<String> {
        let folder = py_path(folder);
        if !looks_like_url(Some(url)) {
            return Err(PyErr::new("ValueError", "that is not a link"));
        }
        let exe = join(&folder, YTDLP);
        if !pyfs::is_file(&exe)? {
            return Err(rt("yt-dlp.exe is missing from the player folder - run 'set up the video player' again"));
        }
        let out_dir = join(&folder, DOWNLOADS);
        mkdir(&out_dir)?;
        let say = say_of(on_log);
        let prog = |p: i64, t: &str| {
            if let Some(f) = on_prog {
                f(p, t)
            }
        };
        // YouTube stopped offering combined video+audio files (checked
        // 2026-09-02), so a download is always a merge and ffmpeg is not
        // optional.
        if !has_ffmpeg(&folder)? {
            return Err(rt("ffmpeg.exe is missing from the player folder; the download button fetches it once"));
        }
        let cap = if full_quality { 2160 } else { 1440 };
        let fmt = format!("bv*[ext=mp4][height<={cap}]+ba[ext=m4a]/bv*[height<={cap}]+ba/b");
        let tools = tools_dir(&folder);
        let args: Vec<String> = [
            exe.as_str(), "--no-playlist", "--newline", "-f", &fmt,
            "--merge-output-format", "mp4",
            "-o", &join(&out_dir, "%(title).80s [%(id)s].%(ext)s"),
            "--print", "after_move:filepath", "--no-simulate", "--no-quiet",
            "--progress", "--ffmpeg-location", &tools, strip(url),
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        say(&format!("      yt-dlp: best video up to {cap}p + audio, merged to mp4"));
        let opts = Opts {
            cwd: Some(tools.clone()),
            stdout: dlss5_child::Io::Pipe,
            stderr: dlss5_child::Io::Stdout,
            creationflags: CREATE_NO_WINDOW,
            ..Default::default()
        };
        let mut proc = self.sys.popen(&args, &opts)?;
        static RX: OnceLock<Pat> = OnceLock::new();
        let rx = RX.get_or_init(|| Pat::new(r"\[download\]\s+([\d.]+)%(.*)", r"\[download\]\s+([\d.]+)%(.*)", Tail::None));
        let mut result: Option<String> = None;
        let mut tail: Vec<String> = Vec::new();
        let mut errors: Vec<String> = Vec::new();
        let low_out = out_dir.to_lowercase();
        while let Some(raw) = proc.read_line()? {
            // text mode: utf8 with "replace", universal newlines
            let text = dlss5_core::py::text::decode_replace(&raw);
            for piece in universal_lines(&text) {
                let line = piece.trim_end_matches(dlss5_core::py::isspace).to_string();
                if line.is_empty() {
                    continue;
                }
                tail.push(line.clone());
                if tail.len() > 8 {
                    tail.remove(0);
                }
                // FIXED (video-download): "[download] 1.2.3%" made float()
                // raise out of the download; it is an ordinary line now.
                let m = rx.search(&line).filter(|m| float_s(m.group(&line, 1).unwrap_or("")).is_ok());
                if let Some(m) = m {
                    let v = float_s(m.group(&line, 1).unwrap_or(""))?;
                    let p = PyInt::from_f64(v).map_err(|c| PyErr::new(c, ""))?;
                    let rest = chars_take(m.group(&line, 2).unwrap_or(""), 60);
                    prog(i64_of(&p)?, &format!("downloading{rest}"));
                    continue;
                }
                if line.starts_with('[') && !line.contains("ERROR") {
                    say(&format!("      {}", chars_take(&line, 120)));
                } else if line.contains("ERROR") {
                    errors.push(line.clone());
                    say(&format!("      !! {}", chars_take(&line, 160)));
                } else {
                    let cand = py_path(&line);
                    if !suffix(&pp::name(&cand)).is_empty() && line.to_lowercase().contains(&low_out) {
                        result = Some(cand);
                    }
                }
            }
        }
        let rc = proc.wait(None)?;
        // The file is the answer (#1034: 100% downloaded, fixed up, saved,
        // and a non-zero exit afterwards was reported as a failed download).
        let good = match &result {
            Some(r) => pyfs::is_file(r)? && pyfs::stat_raw(r)?.1 > 0,
            None => false,
        };
        if good {
            if rc != 0 {
                let why = errors.last().map(|e| format!(": {}", chars_take(e, 160))).unwrap_or_default();
                say(&format!("      yt-dlp ended with exit code {rc} after saving the file{why}"));
            }
        } else {
            let pick: Vec<String> = if !errors.is_empty() {
                errors.iter().skip(errors.len().saturating_sub(2)).cloned().collect()
            } else {
                tail.iter().skip(tail.len().saturating_sub(3)).cloned().collect()
            };
            return Err(rt(format!("yt-dlp failed (exit {rc}): {}", pick.join(" | "))));
        }
        let r = result.unwrap();
        prog(100, &pp::name(&r));
        Ok(r)
    }

    /// DirectShow video devices, as ffmpeg names them.
    pub fn list_cameras(&self, folder: &str) -> Vec<String> {
        let ff = join(&tools_dir(folder), FFMPEG);
        if !pyfs::is_file(&ff).unwrap_or(false) {
            return Vec::new();
        }
        let args: Vec<String> = [ff.as_str(), "-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let Ok(out) = self.sys.run_text(&args, &Opts { creationflags: CREATE_NO_WINDOW, ..Default::default() }, Some(20.0), Some("utf8"), true)
        else {
            return Vec::new();
        };
        static RX: OnceLock<Pat> = OnceLock::new();
        let rx = RX.get_or_init(|| Pat::new(r#""([^"]+)"\s+\(video\)"#, r#""([^"]+)"\s+\(video\)"#, Tail::None));
        let text = format!("{}\n{}", out.stderr.unwrap_or_default(), out.stdout.unwrap_or_default());
        let mut cams: Vec<String> = Vec::new();
        for line in dlss5_core::py::splitlines(&text) {
            if let Some(m) = rx.search(line) {
                let c = m.group(line, 1).unwrap_or("").to_string();
                if !cams.contains(&c) {
                    cams.push(c);
                }
            }
        }
        cams
    }

    /// Start the camera stream and the player on it. Returns the ffmpeg
    /// process's pid.
    pub fn start_webcam(self: &Arc<Self>, folder: &str, camera: &str, size: &str, fps: i64) -> PyResult<u32> {
        self.stop_webcam();
        let tools = tools_dir(folder);
        let ff = join(&tools, FFMPEG);
        if !pyfs::is_file(&ff)? {
            return Err(rt(
                "ffmpeg is not in the player's tools folder yet - run one download first, or press 'set up the video player' again",
            ));
        }
        let command = |requested: bool| -> Vec<String> {
            let mut c: Vec<String> = [ff.as_str(), "-hide_banner", "-loglevel", "error", "-f", "dshow", "-rtbufsize", "64M"]
                .iter()
                .map(|s| s.to_string())
                .collect();
            if requested {
                c.extend(["-video_size".to_string(), size.to_string(), "-framerate".into(), fps.to_string()]);
            }
            c.extend(
                [
                    "-i".to_string(),
                    format!("video={camera}"),
                    "-vcodec".into(), "libx264".into(), "-preset".into(), "ultrafast".into(), "-tune".into(), "zerolatency".into(),
                    "-g".into(), fps.to_string(), "-pix_fmt".into(), "yuv420p".into(), "-f".into(), "mpegts".into(),
                    format!("udp://127.0.0.1:{WEBCAM_PORT}?pkt_size=1316"),
                ],
            );
            c
        };
        let opts = Opts { cwd: Some(tools.clone()), creationflags: CREATE_NO_WINDOW, ..Default::default() };
        let mut p = self.sys.popen(&command(true), &opts)?;
        self.sys.sleep(2.0);
        if p.poll().is_some() {
            // The size/rate was refused: try the camera's own default.
            self.st().webcam = Some(p);
            p = self.sys.popen(&command(false), &opts)?;
            self.sys.sleep(2.0);
            if p.poll().is_some() {
                self.st().webcam = None;
                return Err(rt(format!("ffmpeg could not open the camera '{camera}' - is another app using it?")));
            }
        }
        let pid = p.pid();
        self.st().webcam = Some(p);
        self.launch(folder, WEBCAM_URL)?;
        Ok(pid)
    }

    /// (the webcam/capture process's pid, whether a window feed is set)
    pub fn state(&self) -> (Option<u32>, bool) {
        let st = self.st();
        (st.webcam.as_ref().map(|p| p.pid()), st.feed.is_some())
    }

    /// Frames the window capture has pushed so far (0 for the screen method).
    pub fn capture_frames_sent(&self) -> u64 {
        self.st().feed.as_ref().map(|f| f.frames.load(Ordering::SeqCst)).unwrap_or(0)
    }

    // -------------------------------------------------------- the desktop

    /// (left, top, right, bottom) of every monitor, primary first.
    pub fn monitors(&self) -> Vec<Rect> {
        let u = self.user32();
        let mut out = u.monitors().unwrap_or_default();
        out.sort_by_key(|r| (r.0 != 0 || r.1 != 0, r.0, r.1));
        if out.is_empty() {
            out.push((0, 0, 1920, 1080));
        }
        out
    }

    /// Every monitor, then every visible window big enough to matter.
    pub fn list_screens(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        self.st().windows_by_title.clear();
        let r: PyResult<()> = (|| {
            let u = self.user32();
            let n = self.monitors().len();
            out.extend((0..n).map(|i| format!("{SCREEN_PREFIX}{}", i + 1)));
            let mut titles: Vec<String> = Vec::new();
            for h in u.windows()? {
                if u.is_visible(h) {
                    let ln = u.text_length(h);
                    if ln != 0 {
                        let t = u.text(h, ln + 1);
                        let (l, tp, r, b) = u.rect(h);
                        if r - l >= 320 && b - tp >= 200 && !titles.contains(&t) && !t.starts_with("DLSS 5 Autopilot") {
                            titles.push(t.clone());
                            self.st().windows_by_title.push((t, h));
                        }
                    }
                }
            }
            out.extend(titles.iter().map(|t| format!("{WINDOW_PREFIX}{t}")));
            Ok(())
        })();
        let _ = r;
        if out.is_empty() {
            out.push(format!("{SCREEN_PREFIX}1"));
        }
        out
    }

    /// video._windows_by_title as the last list_screens() left it: (title,
    /// hwnd) in the order it found them (core/mirror.py reads it).
    pub fn windows_by_title(&self) -> Vec<(String, isize)> {
        self.st().windows_by_title.clone()
    }

    /// (x, y, w, h) of a window
    pub fn rect(&self, h: isize) -> Rect {
        let (l, t, r, b) = self.user32().rect(h);
        (l, t, r - l, b - t)
    }

    pub fn monitor_of(&self, rect: Rect) -> Rect {
        let (x, y, wd, ht) = rect;
        let (cx, cy) = (x + wd.div_euclid(2), y + ht.div_euclid(2));
        for m in self.monitors() {
            if m.0 <= cx && cx < m.2 && m.1 <= cy && cy < m.3 {
                return m;
            }
        }
        self.monitors()[0]
    }

    /// Restore and place a window; topmost keeps the player above the source.
    pub fn move_window(&self, h: isize, rect: Rect, topmost: bool) {
        let u = self.user32();
        let (x, y, wd, ht) = rect;
        u.show_window(h, 9);
        u.set_window_pos(h, if topmost { -1 } else { 0 }, x, y, wd, ht, 0x0040);
    }

    /// The player's main window once it exists, or None.
    ///
    /// MPC-HC runs as a single instance: a second start hands the URL to the
    /// running one and exits, so the pid we launched may own no window.
    /// After a few seconds the window is looked up by its class instead.
    pub fn player_hwnd(&self, pid: u32, timeout: f64) -> Option<isize> {
        let u = self.user32();
        let deadline = self.sys.monotonic() + timeout;
        let by_class_after = self.sys.monotonic() + 3.0;
        while self.sys.monotonic() < deadline {
            if self.sys.monotonic() > by_class_after {
                let h = u.find_window(WINDOW_CLASS);
                if h != 0 {
                    return Some(h);
                }
            }
            let mut best: Option<(isize, i64)> = None;
            if let Ok(ws) = u.windows() {
                for h in ws {
                    if u.window_pid(h) == pid && u.is_visible(h) {
                        let (_, _, wd, ht) = self.rect(h);
                        let a = wd as i64 * ht as i64;
                        if best.is_none_or(|b| a > b.1) {
                            best = Some((h, a));
                        }
                    }
                }
            }
            if let Some(b) = best {
                if b.1 > 200 * 200 {
                    return Some(b.0);
                }
            }
            self.sys.sleep(0.25);
        }
        None
    }

    /// The ffmpeg command line that captures `target` into the player's UDP
    /// pipe. `region` is (x, y, w, h) in desktop coordinates, captured
    /// through Desktop Duplication on the GPU. `gpu` false is the fallback
    /// when NVENC or Desktop Duplication refuses: GDI capture and libx264.
    pub fn capture_command(&self, ff: &str, _target: &str, fps: i64, gpu: bool, region: Option<Rect>, output_idx: i64)
        -> PyResult<Vec<String>> {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<String>>();
        let base = s(&[&py_path(ff), "-hide_banner", "-loglevel", "error"]);
        let out = s(&["-g", &fps.to_string(), "-f", "mpegts", &format!("udp://127.0.0.1:{WEBCAM_PORT}?pkt_size=1316")]);
        let x264 = s(&["-vcodec", "libx264", "-preset", "ultrafast", "-tune", "zerolatency", "-pix_fmt", "yuv420p"]);
        if !gpu {
            let mut cmd = base;
            cmd.extend(s(&["-f", "gdigrab", "-framerate", &fps.min(30).to_string()]));
            let region = match region {
                Some(r) => r,
                None => {
                    // gdigrab knows no monitor index: the whole virtual
                    // desktop, all monitors and the parked player included.
                    // Cut this monitor out.
                    let mons = self.monitors();
                    let n = mons.len() as i64;
                    let mut i = output_idx.min(n - 1);
                    if i < 0 {
                        i += n;
                    }
                    if i < 0 {
                        return Err(PyErr::new("IndexError", "list index out of range"));
                    }
                    let m = mons[i as usize];
                    let ox = mons.iter().map(|r| r.0).min().unwrap();
                    let oy = mons.iter().map(|r| r.1).min().unwrap();
                    (m.0 - ox, m.1 - oy, (m.2 - m.0) & !1, (m.3 - m.1) & !1)
                }
            };
            let (x, y, wd, ht) = region;
            cmd.extend(s(&["-offset_x", &x.to_string(), "-offset_y", &y.to_string(), "-video_size", &format!("{wd}x{ht}")]));
            cmd.extend(s(&["-i", "desktop"]));
            cmd.extend(x264);
            cmd.extend(out);
            return Ok(cmd);
        }
        let mut grab = format!("ddagrab=output_idx={output_idx}:framerate={fps}");
        if let Some((x, y, wd, ht)) = region {
            grab.push_str(&format!(":offset_x={x}:offset_y={y}:video_size={wd}x{ht}"));
        }
        let mut cmd = base;
        cmd.extend(s(&["-init_hw_device", "d3d11va", "-filter_complex", &grab, "-c:v", "h264_nvenc", "-preset", "p1", "-tune", "ll", "-zerolatency", "1"]));
        cmd.extend(out);
        Ok(cmd)
    }

    /// (region, output_idx, player_rect, other_monitor) for a target.
    ///
    /// region None = the whole monitor. player_rect is where the player is
    /// parked; other_monitor says that rect is a different monitor
    /// (maximise there) rather than a strip beside the capture.
    pub fn plan_capture(&self, target: &str) -> (Option<Rect>, i64, Option<Rect>, bool) {
        let mons = self.monitors();
        let rest: String = target.chars().skip(SCREEN_PREFIX.chars().count()).collect();
        let idx = match int_s(&rest) {
            Ok(v) => {
                let v = v.sub(&PyInt::from_i64(1));
                if v.cmp_i64(0) == std::cmp::Ordering::Less {
                    0
                } else {
                    v.to_i64().unwrap_or(i64::MAX)
                }
            }
            Err(_) => 0,
        };
        let idx = idx.min(mons.len() as i64 - 1);
        let mon = mons[idx as usize];
        if mons.len() > 1 {
            let o = mons[((idx + 1) as usize) % mons.len()];
            return (None, idx, Some((o.0, o.1, o.2 - o.0, o.3 - o.1)), true);
        }
        let (cap, park) = split_layout(mon);
        (Some((cap.0 - mon.0, cap.1 - mon.1, cap.2, cap.3)), idx, Some(park), false)
    }

    /// Start capturing a screen or a window and the player on it.
    ///
    /// Returns the ffmpeg process's pid (None for a window). The player is
    /// parked where the capture cannot see it (the other monitor, or the
    /// right-hand strip of this one).
    pub fn start_screen(self: &Arc<Self>, folder: &str, target: &str, fps: i64) -> PyResult<Option<u32>> {
        self.stop_webcam();
        let tools = tools_dir(folder);
        let ff = join(&tools, FFMPEG);
        if !pyfs::is_file(&ff)? {
            return Err(rt(
                "ffmpeg is not in the player's tools folder yet - run one download first, or press 'set up the video player' again",
            ));
        }
        let exe = join(&py_path(folder), PLAYER_EXE);
        if let Some(title) = target.strip_prefix(WINDOW_PREFIX) {
            let hwnd = self.st().windows_by_title.iter().find(|(t, _)| t == title).map(|(_, h)| *h);
            let hwnd = match hwnd {
                Some(h) if h != 0 && self.user32().is_window(h) => h,
                _ => return Err(rt("that window is gone - press refresh and pick it again")),
            };
            if self.user32().is_iconic(hwnd) {
                self.user32().show_window(hwnd, 9); // SW_RESTORE: a minimised window has no surface
            }
            let feed = WindowFeed::new(&ff, hwnd, fps, None);
            let handle = feed.start(self);
            self.st().feed = Some(feed);
            self.sys.sleep(2.0);
            if !handle.alive() {
                self.st().feed = None;
                return Err(rt(format!("could not capture '{target}'")));
            }
            self.sys.popen(&[exe, WEBCAM_URL.into(), "/play".into()], &Opts { cwd: Some(py_path(folder)), ..Default::default() })?;
            self.watch_player();
            return Ok(None);
        }
        let (region, idx, park, other) = self.plan_capture(target);
        let opts = Opts { cwd: Some(tools.clone()), creationflags: CREATE_NO_WINDOW, ..Default::default() };
        let mut started: Option<Box<dyn Proc>> = None;
        for gpu in [true, false] {
            let mut p = self.sys.popen(&self.capture_command(&ff, target, fps, gpu, region, idx)?, &opts)?;
            self.sys.sleep(2.0);
            if p.poll().is_none() {
                started = Some(p);
                break;
            }
            self.st().webcam = Some(p);
        }
        let Some(p) = started else {
            self.st().webcam = None;
            return Err(rt(format!(
                "ffmpeg could not capture '{target}' - a window has to be open and not minimised; a screen number has to exist"
            )));
        };
        let pid = p.pid();
        self.st().webcam = Some(p);
        let player = self.sys.popen(&[exe, WEBCAM_URL.into(), "/play".into()], &Opts { cwd: Some(py_path(folder)), ..Default::default() })?;
        let player_pid = player.pid();
        let me = Arc::clone(self);
        self.sys.spawn(
            "park_player",
            Box::new(move || {
                let Some(h) = me.player_hwnd(player_pid, 8.0) else { return };
                let Some(park) = park else { return };
                let end = me.sys.monotonic() + 12.0;
                if other {
                    // The other monitor: move once, maximise once. A maximised
                    // window reports its rect with the invisible border, so it
                    // is judged by which monitor holds it, not by pixels.
                    let target = (park.0, park.1, park.0 + park.2, park.1 + park.3);
                    while me.sys.monotonic() < end {
                        if me.monitor_of(me.rect(h)) != target {
                            me.move_window(h, park, false);
                            me.user32().show_window(h, 3); // SW_MAXIMIZE
                        }
                        me.sys.sleep(0.5);
                    }
                    return;
                }
                // The player re-sizes itself when the stream arrives; keep
                // putting it back for a while, then leave it to the person.
                while me.sys.monotonic() < end {
                    let r = me.rect(h);
                    if (r.0, r.1) != (park.0, park.1) || r.2 != park.2 {
                        me.move_window(h, park, true);
                    }
                    me.sys.sleep(0.5);
                }
            }),
        );
        self.watch_player();
        Ok(Some(pid))
    }

    /// Stop the capture when the player window goes away.
    ///
    /// Capture, encoding and UDP would otherwise run until 'stop' with nobody
    /// listening. The player is watched by window class (single instance),
    /// on a thread that stands down when a newer capture starts.
    fn watch_player(self: &Arc<Self>) {
        let gen = self.watch_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let me = Arc::clone(self);
        self.sys.spawn(
            "run",
            Box::new(move || {
                let mut seen = false;
                let end = me.sys.monotonic() + 15.0;
                while gen == me.watch_gen.load(Ordering::SeqCst) {
                    let h = me.user32().find_window(WINDOW_CLASS);
                    if h != 0 {
                        seen = true;
                    } else if seen || me.sys.monotonic() > end {
                        if gen == me.watch_gen.load(Ordering::SeqCst) {
                            me.stop_webcam();
                        }
                        return;
                    }
                    me.sys.sleep(2.0);
                }
            }),
        );
    }

    /// Take the player out of the topmost band it was parked in.
    pub fn unpark_player(&self) {
        let u = self.user32();
        let h = u.find_window(WINDOW_CLASS);
        if h != 0 {
            u.set_window_pos(h, -2, 0, 0, 0, 0, 0x0001 | 0x0002); // NOTOPMOST, NOSIZE|NOMOVE
        }
    }

    pub fn stop_webcam(&self) {
        self.watch_gen.fetch_add(1, Ordering::SeqCst); // stands the player watcher down
        let feed = self.st().feed.take();
        if let Some(f) = feed {
            f.stop();
        }
        self.unpark_player();
        let cam = self.st().webcam.take();
        if let Some(mut p) = cam {
            if p.kill().is_ok() {
                let _ = p.wait(Some(3.0));
            }
        }
    }

    /// Press the add-on's toggle key in the running player.
    ///
    /// The DLSS 5 add-on reads its hotkey through ReShade's input hook, which
    /// only sees real keyboard input aimed at the player's window - a posted
    /// message is ignored. So the player is brought to the front and F6 is
    /// pressed for real. Returns false when no player window exists.
    pub fn toggle_nr(&self) -> bool {
        let u = &*self.desk;
        let h = u.find_window(WINDOW_CLASS);
        if h == 0 {
            return false;
        }
        if u.is_iconic(h) {
            u.show_window(h, 9);
        }
        u.set_foreground(h);
        u.kernel_sleep(250);
        u.key(0x75, 0x40, 0);
        u.kernel_sleep(80);
        u.key(0x75, 0x40, 0x0002);
        true
    }
}

/// rb"^NRPROG (\d+) ([\d.]+)" on one stderr line: (n, float(f)).
fn nrprog(raw: &[u8]) -> Option<(PyInt, PyResult<f64>)> {
    let rest = raw.strip_prefix(b"NRPROG ")?;
    let nd = rest.iter().take_while(|c| c.is_ascii_digit()).count();
    if nd == 0 || rest.get(nd) != Some(&b' ') {
        return None;
    }
    let f = &rest[nd + 1..];
    let fd = f.iter().take_while(|c| c.is_ascii_digit() || **c == b'.').count();
    if fd == 0 {
        return None;
    }
    let n = PyInt::from_digits(false, std::str::from_utf8(&rest[..nd]).unwrap());
    Some((n, float_s(std::str::from_utf8(&f[..fd]).unwrap())))
}

/// ((x, y, w, h) captured, (x, y, w, h) for the player) on one monitor.
///
/// Even numbers throughout - the encoder wants them - and the split lands on
/// the captured side's edge, so the player never overlaps the capture.
pub fn split_layout(mon: Rect) -> (Rect, Rect) {
    let (left, top, right, bottom) = mon;
    let (width, height) = (right - left, bottom - top);
    let cw = ((width as f64 * SPLIT).trunc() as i32) & !1;
    let ch = height & !1;
    ((left, top, cw, ch), (left + cw, top, width - cw, height))
}

/// ffmpeg reading raw BGRA frames on stdin and streaming them to the player.
pub fn window_pipe_command(ff: &str, width: i64, height: i64, fps: i64, gpu: bool) -> Vec<String> {
    let mut v: Vec<String> = [
        py_path(ff).as_str(), "-hide_banner", "-loglevel", "error", "-f", "rawvideo",
        "-pix_fmt", "bgra", "-s", &format!("{width}x{height}"), "-r", &fps.to_string(), "-i", "-",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let enc: &[&str] = if gpu {
        &["-c:v", "h264_nvenc", "-preset", "p1", "-tune", "ll", "-zerolatency", "1"]
    } else {
        &["-vcodec", "libx264", "-preset", "ultrafast", "-tune", "zerolatency", "-pix_fmt", "yuv420p"]
    };
    v.extend(enc.iter().map(|s| s.to_string()));
    v.extend(["-g".into(), fps.to_string(), "-f".into(), "mpegts".into(), format!("udp://127.0.0.1:{WEBCAM_PORT}?pkt_size=1316")]);
    v
}

/// (frames delivered, motion vectors alive) logged after wall time t0.
///
/// The feed log carries hh:mm:ss.mmm stamps only, so the day is taken from
/// t0, and a stamp more than half a day away from t0 is moved to the
/// neighbouring day - a stream started just before midnight otherwise read
/// every line as tomorrow's.
pub fn feed_frames_since(folder: &str, t0: f64) -> PyResult<(PyInt, bool)> {
    use chrono::{Local, NaiveDateTime, NaiveTime, TimeZone};
    let p = join(&py_path(folder), "dlss5-feed.log");
    let text = match dlss5_core::py::os::read_text_replace(Path::new(&p)) {
        Ok(t) => t,
        Err(_) => return Ok((PyInt::zero(), false)),
    };
    let secs = t0.floor();
    let day = Local
        .timestamp_opt(secs as i64, ((t0 - secs) * 1e9) as u32)
        .earliest()
        .ok_or_else(|| PyErr::new("OSError", "[Errno 22] Invalid argument"))?
        .date_naive();
    static STAMP: OnceLock<Pat> = OnceLock::new();
    static FRAME: OnceLock<Pat> = OnceLock::new();
    static NZ: OnceLock<Pat> = OnceLock::new();
    let stamp_rx = STAMP.get_or_init(|| Pat::new(r"(\d\d):(\d\d):(\d\d)\.(\d+)\s+(.*)", r"^(\d\d):(\d\d):(\d\d)\.(\d+)\s+(.*)", Tail::None));
    let frame_rx = FRAME.get_or_init(|| Pat::new(r"frame (\d+) delivered", r"frame (\d+) delivered", Tail::None));
    let nz_rx = NZ.get_or_init(|| Pat::new(r"(\d+)% non-zero", r"(\d+)% non-zero", Tail::None));
    let mut frames = PyInt::zero();
    let mut mv = false;
    for line in dlss5_core::py::splitlines(&text) {
        let Some(m) = stamp_rx.search(line) else { continue };
        let g = |i| m.group(line, i).unwrap_or("");
        let part = |i: usize, hi: i64, what: &str| -> PyResult<u32> {
            let v = int_s(g(i))?;
            match v.to_i64() {
                Some(x) if (0..=hi).contains(&x) => Ok(x as u32),
                _ => Err(PyErr::new("ValueError", format!("{what} must be in 0..{hi}"))),
            }
        };
        // FIXED (video-stamp): a stamp out of range (25:00:00, 12:61:00)
        // raised ValueError out of the frame count; the line is skipped.
        let (Ok(h), Ok(mi), Ok(s)) = (part(1, 23, "hour"), part(2, 59, "minute"), part(3, 59, "second")) else {
            continue;
        };
        let ms: String = g(4).chars().take(3).collect();
        let ms = format!("{ms:0<3}");
        let us = (i64_of(&int_s(&ms)?)? * 1000) as u32;
        let ndt = NaiveDateTime::new(day, NaiveTime::from_hms_micro_opt(h, mi, s, us).unwrap());
        let local = Local.from_local_datetime(&ndt);
        let dt = local.earliest().or_else(|| Local.from_local_datetime(&(ndt + chrono::Duration::hours(1))).earliest());
        let Some(dt) = dt else { continue };
        let mut stamp = dt.timestamp() as f64 + dt.timestamp_subsec_micros() as f64 / 1e6;
        if stamp - t0 > 43200.0 {
            stamp -= 86400.0;
        } else if t0 - stamp > 43200.0 {
            stamp += 86400.0;
        }
        if stamp < t0 - 1.0 {
            continue;
        }
        let rest = g(5);
        if let Some(fm) = frame_rx.search(rest) {
            let n = int_s(fm.group(rest, 1).unwrap_or(""))?;
            if n > frames {
                frames = n;
            }
        }
        if let Some(pm) = nz_rx.search(rest) {
            if rest.contains("MV probe") && int_s(pm.group(rest, 1).unwrap_or(""))?.cmp_i64(0) == std::cmp::Ordering::Greater {
                mv = true;
            }
        }
    }
    Ok((frames, mv))
}

// ------------------------------------------------------------ window feed

/// Where a window feed's lines go.
pub type FeedLog = Box<dyn Fn(&str) + Send + Sync>;

/// Captures one window at `fps` and pumps it through ffmpeg to the player.
///
/// Runs on its own thread. A window that is minimised keeps sending its
/// last frame; a window that changes size restarts the encoder at the new
/// size; a window that closes ends the feed.
pub struct WindowFeed {
    pub ff: String,
    pub hwnd: isize,
    pub fps: i64,
    log: Option<FeedLog>,
    proc: Mutex<Option<Box<dyn Proc>>>,
    pub frames: AtomicU64,
    gpu: AtomicBool,
    since_open: AtomicU64,
    stopped: AtomicBool,
}

impl WindowFeed {
    pub fn new(ff: &str, hwnd: isize, fps: i64, log: Option<FeedLog>) -> Arc<WindowFeed> {
        Arc::new(WindowFeed {
            ff: py_path(ff),
            hwnd,
            fps: fps.clamp(1, 60),
            log,
            proc: Mutex::new(None),
            frames: AtomicU64::new(0),
            gpu: AtomicBool::new(true),
            since_open: AtomicU64::new(0),
            stopped: AtomicBool::new(false),
        })
    }

    fn say(&self, s: &str) {
        if let Some(f) = &self.log {
            f(s)
        }
    }

    fn proc(&self) -> std::sync::MutexGuard<'_, Option<Box<dyn Proc>>> {
        self.proc.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn start(self: &Arc<Self>, v: &Arc<Video>) -> Arc<dyn Handle> {
        let me = Arc::clone(self);
        let video = Arc::clone(v);
        v.sys.spawn("_run", Box::new(move || {
            let _ = me.run(&video); // an exception ends the thread
        }))
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        let p = self.proc().take();
        if let Some(mut p) = p {
            let _ = p.close_stdin();
            if p.kill().is_ok() {
                let _ = p.wait(Some(3.0));
            }
        }
    }

    fn open(&self, v: &Video, wd: i64, ht: i64, gpu: bool) -> PyResult<Option<Box<dyn Proc>>> {
        self.gpu.store(gpu, Ordering::SeqCst);
        self.since_open.store(0, Ordering::SeqCst);
        let opts = Opts {
            stdin: dlss5_child::Io::Pipe,
            cwd: Some(pp::parent(&self.ff)),
            creationflags: CREATE_NO_WINDOW,
            ..Default::default()
        };
        match v.sys.popen(&window_pipe_command(&self.ff, wd, ht, self.fps, gpu), &opts) {
            Ok(p) => Ok(Some(p)),
            Err(e) if e.isa("OSError") => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// _run: the loop itself; an exception it does not catch comes back
    /// (in Python it ends the thread, without stop_encoder).
    pub fn run(&self, v: &Video) -> PyResult<()> {
        let u = v.user32();
        let interval = 1.0 / self.fps as f64;
        let (mut wd, mut ht) = (0i32, 0i32);
        let mut last: Vec<u8> = Vec::new();
        let mut nxt = v.sys.monotonic();
        while !self.stopped.load(Ordering::SeqCst) {
            if !u.is_window(self.hwnd) {
                self.say("      the captured window closed - feed ended");
                break;
            }
            let (w2, h2, buf) = if u.is_iconic(self.hwnd) { (wd, ht, last.clone()) } else { v.desk.grab(self.hwnd) };
            if w2 != 0 && (w2, h2) != (wd, ht) {
                if self.proc().is_some() {
                    self.say(&format!("      window resized to {w2}x{h2} - restarting the encoder"));
                    self.stop_encoder();
                }
                wd = w2;
                ht = h2;
                let p = self.open(v, wd as i64, ht as i64, true)?;
                let none = p.is_none();
                *self.proc() = p;
                if none {
                    self.say("      ffmpeg refused the raw pipe - feed ended");
                    break;
                }
            }
            if !buf.is_empty() {
                let wrote = {
                    let mut g = self.proc();
                    g.as_mut().map(|p| p.write_stdin(&buf))
                };
                match wrote {
                    Some(Ok(())) => {
                        self.frames.fetch_add(1, Ordering::SeqCst);
                        self.since_open.fetch_add(1, Ordering::SeqCst);
                        last = buf;
                    }
                    Some(Err(e)) if e.isa("OSError") || e.isa("ValueError") => {
                        // ValueError: stdin already closed by stop() on another thread
                        if self.stopped.load(Ordering::SeqCst) {
                            break;
                        }
                        if self.gpu.load(Ordering::SeqCst) && (self.since_open.load(Ordering::SeqCst) as i64) < self.fps {
                            // ffmpeg opens the encoder at the first frame:
                            // NVENC refusing it shows up here, not at Popen
                            self.say("      NVENC refused the raw pipe - using the CPU encoder");
                            self.stop_encoder();
                            let p = self.open(v, wd as i64, ht as i64, false)?;
                            let none = p.is_none();
                            *self.proc() = p;
                            if none {
                                self.say("      ffmpeg refused the raw pipe - feed ended");
                                break;
                            }
                            continue;
                        }
                        self.say("      ffmpeg went away - feed ended");
                        break;
                    }
                    Some(Err(e)) => return Err(e),
                    None => {}
                }
            }
            nxt += interval;
            let delay = nxt - v.sys.monotonic();
            if delay > 0.0 {
                v.sys.sleep(delay);
            } else {
                nxt = v.sys.monotonic();
            }
        }
        self.stop_encoder();
        Ok(())
    }

    pub fn stop_encoder(&self) {
        let p = self.proc().take();
        if let Some(mut p) = p {
            let r = p.close_stdin().and_then(|_| p.wait(Some(3.0)).map(|_| ()));
            if r.is_err() {
                let _ = p.kill();
            }
        }
    }
}
