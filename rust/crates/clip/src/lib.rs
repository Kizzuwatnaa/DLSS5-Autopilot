//! Before/after clip: a short MP4 of the game with DLSS 5 on, off, on. A
//! port of core/clip.py's pure parts: the toggle key from ReShade.ini, the
//! timeline, the label filter, the capture region, the ffmpeg command line,
//! the -progress clock and the output name; `machine` is the recording
//! itself (ffmpeg, window lookup, SendInput) and the request file.
//!
//! The label "DLSS 5 on" / "DLSS 5 off" is burned in by the same ffmpeg
//! filtergraph, on ffmpeg's own clock: no frame passes through the tool.

use std::path::Path;
use std::sync::OnceLock;

use std::cmp::Ordering;

use dlss5_core::py::int::PyInt;
use dlss5_core::py::json::{self as pyjson, cmp_int_float, J};
use dlss5_core::py::path::{pathlib_str, pjoin};
use dlss5_core::py::{strip, time as pytime};
use dlss5_reshade_ini::Ini;
use regex::Regex;

pub mod machine;
pub use machine::{find_ffmpeg, find_window, poll, press, record, take_request};

pub const DEFAULT_SECONDS: f64 = 20.0;
/// The in-game probe add-on asks for a clip by writing this file next to the
/// game's exe: {"seconds": 20, "utc": <unix time it was written>}. It must
/// write a temporary name and rename it, so a poll never reads half a file.
pub const REQUEST: &str = "dlss5-clip-request.json";
/// A request older than this is left over from an earlier session (the tool
/// was not running when it was written): recording now would surprise.
pub const REQUEST_MAX_AGE: i64 = 120;
/// ...and one from the future by more than clock jitter is not ours either.
pub const REQUEST_SKEW: i64 = 5;
pub const MIN_SECONDS: f64 = 3.0;
pub const MAX_SECONDS: f64 = 120.0;
pub const FPS: i64 = 60;
/// ReShade's default effect toggle: Scroll Lock (VK_SCROLL).
pub const DEFAULT_VK: i64 = 0x91;
pub const ON: &str = "DLSS 5 on";
pub const OFF: &str = "DLSS 5 off";
pub const FOLDER: &str = "DLSS5-Autopilot";
pub const FONT: &str = "segoeuib.ttf";
pub const NO_FFMPEG: &str = "ffmpeg was not found - open the video player page once and fetch \
ffmpeg there (one download), or put ffmpeg.exe on PATH";
pub const NOT_BOUND: &str = "ReShade's effect toggle key is not bound - set one in ReShade's \
settings tab (Effect toggle key)";

pub type Key = (i64, bool, bool, bool);
pub type Rect = (i64, i64, i64, i64);

/// ReShade's "vk,ctrl,shift,alt" -> (vk, ctrl, shift, alt).
///
/// Read the way compare.key_name reads KeyScreenshot: missing or unreadable
/// means the default; 0 means the user unbound it (record() refuses then,
/// pressing nothing is not a clip). A VK outside a byte is not a key
/// SendInput can press, so that is the default as well.
pub fn effect_key(spec: Option<&str>) -> Key {
    let dflt = (DEFAULT_VK, false, false, false);
    let Some(spec) = spec.filter(|s| !s.is_empty()) else { return dflt };
    let parts: Vec<&str> = spec.split(',').map(strip).collect();
    let Ok(vk) = PyInt::parse_str(parts[0]) else { return dflt };
    let Some(vk) = vk.to_i64().filter(|v| (0..=255).contains(v)) else { return dflt };
    let f = |i: usize| parts.get(i).map(|s| !s.is_empty() && *s != "0").unwrap_or(false);
    (vk, f(1), f(2), f(3))
}

pub fn read_effect_key(game_dir: &str) -> Key {
    let dir = pathlib_str(game_dir);
    effect_key(Ini::load(Path::new(&pjoin(&dir, "ReShade.ini"))).get("INPUT", "KeyEffects"))
}

/// A JSON number inside lo..=hi, Python's exact int/float comparison; bools
/// are not numbers here.
fn within(v: &J, lo: &PyInt, hi: &PyInt) -> bool {
    match v {
        J::Int(i) => i >= lo && i <= hi,
        J::Float(f) => {
            f.is_finite()
                && matches!(cmp_int_float(lo, *f), Some(Ordering::Less | Ordering::Equal))
                && matches!(cmp_int_float(hi, *f), Some(Ordering::Greater | Ordering::Equal))
        }
        _ => false,
    }
}

/// The clip length a request file asks for, None when it asks for nothing
/// usable: not a JSON object, seconds out of range, utc missing, stale or
/// ahead of `now`. A missing "seconds" means the default.
pub fn parse_request(text: &str, now: i64) -> Option<f64> {
    let Ok(J::Dict(d)) = pyjson::loads(text.trim_start_matches('\u{feff}')) else { return None };
    let dflt = J::Float(DEFAULT_SECONDS);
    let s = d.get_str("seconds").unwrap_or(&dflt);
    let (lo, hi) = (PyInt::from_i64(MIN_SECONDS as i64), PyInt::from_i64(MAX_SECONDS as i64));
    if !within(s, &lo, &hi) {
        return None;
    }
    let utc = d.get_str("utc")?;
    let (a, b) = (PyInt::from_i64(now - REQUEST_MAX_AGE), PyInt::from_i64(now + REQUEST_SKEW));
    if !within(utc, &a, &b) {
        return None;
    }
    match s {
        J::Int(i) => i.to_f64(),
        J::Float(f) => Some(*f),
        _ => None,
    }
}

/// (start, end, effect on) for the three parts of a clip: on, off, on.
/// Err("ValueError") outside MIN..=MAX or not finite.
pub fn timeline(seconds: f64) -> Result<Vec<(f64, f64, bool)>, &'static str> {
    if !seconds.is_finite() || !(MIN_SECONDS..=MAX_SECONDS).contains(&seconds) {
        return Err("ValueError");
    }
    let (a, b) = (seconds / 3.0, seconds * 2.0 / 3.0);
    Ok(vec![(0.0, a, true), (a, b, false), (b, seconds, true)])
}

/// When to press the toggle key, in seconds of ffmpeg's own clock.
pub fn toggles(seconds: f64) -> Result<Vec<f64>, &'static str> {
    Ok(timeline(seconds)?.iter().skip(1).map(|s| s.0).collect())
}

/// drawtext's fontfile for Windows' own Segoe UI Bold, filter-escaped.
///
/// Without a fontfile drawtext asks fontconfig, which a static Windows
/// build has no config for (it prints an error per filter).
pub fn font_arg(windir: &str) -> String {
    let p = format!("{}/Fonts/{FONT}", windir.trim_end_matches(['\\', '/'])).replace('\\', "/");
    if p.contains('\'') {
        return String::new();
    }
    format!("fontfile='{}':", p.replace(':', "\\:"))
}

/// One drawtext per part, each enabled on its own stretch of time.
///
/// gte/lt rather than between(): between() includes both ends, so for one
/// frame at each switch both labels would be drawn over each other.
pub fn label_filter(seconds: f64, font: &str) -> Result<String, &'static str> {
    let segs = timeline(seconds)?;
    let n = segs.len();
    Ok(segs
        .iter()
        .enumerate()
        .map(|(i, (a, b, on))| {
            let when = format!("gte(t,{a:.3}){}", if i == n - 1 { String::new() } else { format!("*lt(t,{b:.3})") });
            format!(
                "drawtext={font}text='{}':fontsize=h/22:fontcolor=white:borderw=3:bordercolor=black@0.8:\
x=w/40:y=h/28:enable='{when}'",
                if *on { ON } else { OFF }
            )
        })
        .collect::<Vec<_>>()
        .join(","))
}

/// (monitor index, (x, y, w, h)) to capture a window's client rect.
///
/// rect is (left, top, right, bottom) on the desktop; mons as
/// video.monitors() gives them, primary first - the index ddagrab's
/// output_idx is given, as video.capture_command does. The rect is cut to
/// the monitor holding its centre and made even (NVENC and yuv420p want
/// even sizes). ddagrab's offsets are from the monitor's corner; gdigrab's
/// from the virtual desktop's. None when nothing of it is on a monitor.
pub fn region_for(rect: Rect, mons: &[Rect], gdi: bool) -> Option<(i64, Rect)> {
    let w = |x: i64| x as i128;
    let (l, t, r, b) = (w(rect.0), w(rect.1), w(rect.2), w(rect.3));
    let (cx, cy) = ((l + r).div_euclid(2), (t + b).div_euclid(2));
    let idx = mons
        .iter()
        .position(|m| w(m.0) <= cx && cx < w(m.2) && w(m.1) <= cy && cy < w(m.3))?;
    let m = mons[idx];
    let (l, t, r, b) = (l.max(w(m.0)), t.max(w(m.1)), r.min(w(m.2)), b.min(w(m.3)));
    let (ww, hh) = ((r - l) & !1, (b - t) & !1);
    if ww < 64 || hh < 64 {
        return None;
    }
    let (ox, oy) = if gdi {
        (mons.iter().map(|x| w(x.0)).min()?, mons.iter().map(|x| w(x.1)).min()?)
    } else {
        (w(m.0), w(m.1))
    };
    Some((idx as i64, ((l - ox) as i64, (t - oy) as i64, ww as i64, hh as i64)))
}

#[derive(Clone, Debug)]
pub struct Opts {
    pub dda: bool,
    pub nvenc: bool,
    pub output_idx: i64,
    pub region: Option<Rect>,
    pub font: String,
}

impl Default for Opts {
    fn default() -> Self {
        Opts { dda: true, nvenc: true, output_idx: 0, region: None, font: String::new() }
    }
}

pub const NVENC_MAX_W: i64 = 4096;
pub const NVENC_FIT: &str = ",scale='min(iw,4096)':-2";


/// The whole recording as one ffmpeg run: grab, label, encode.
///
/// -progress on stdout every 0.1 s is how record() knows ffmpeg's clock,
/// so the key presses land where the labels switch.
pub fn ffmpeg_command(ffmpeg: &str, out: &str, seconds: f64, o: &Opts) -> Result<Vec<String>, &'static str> {
    let mut cmd: Vec<String> = [ffmpeg, "-hide_banner", "-nostdin", "-v", "error", "-y", "-progress", "pipe:1",
        "-stats_period", "0.1"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let vf;
    if o.dda {
        let mut grab = format!("ddagrab=output_idx={}:framerate={FPS}:dup_frames=1", o.output_idx);
        if let Some((x, y, w, h)) = o.region {
            grab += &format!(":offset_x={x}:offset_y={y}:video_size={w}x{h}");
        }
        // one copy to system memory: drawtext works on CPU frames
        cmd.extend(s(&["-f", "lavfi", "-i"]));
        cmd.push(grab + ",hwdownload,format=bgra");
        vf = format!("fps={FPS},") + &label_filter(seconds, &o.font)?;
    } else {
        cmd.extend(s(&["-f", "gdigrab", "-framerate", &FPS.to_string(), "-draw_mouse", "1"]));
        if let Some((x, y, w, h)) = o.region {
            cmd.extend(s(&["-offset_x", &x.to_string(), "-offset_y", &y.to_string(), "-video_size",
                &format!("{w}x{h}")]));
        }
        cmd.extend(s(&["-i", "desktop"]));
        vf = label_filter(seconds, &o.font)?;
    }
    cmd.extend(s(&["-t", &format!("{seconds:.3}")]));
    if o.nvenc {
        // bgra straight into NVENC: the colour conversion happens on the GPU
        // (half the CPU of a format=nv12 filter, measured)
        // H.264 NVENC takes at most 4096 across: a 32:9 window is scaled to
        // that width, its aspect kept and the height even.
        cmd.extend(s(&["-vf", &(vf + NVENC_FIT), "-c:v", "h264_nvenc", "-preset", "p4", "-cq", "21"]));
    } else {
        cmd.extend(s(&["-vf", &(vf + ",format=yuv420p"), "-c:v", "libx264", "-preset", "veryfast", "-crf", "20"]));
    }
    cmd.extend(s(&["-movflags", "+faststart", out]));
    Ok(cmd)
}

/// Seconds recorded so far from one -progress line, None for others.
pub fn progress_time(line: &str) -> Option<f64> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^out_time_us=([0-9]{1,15})$").unwrap());
    let c = re.captures(strip(line))?;
    Some(c[1].parse::<i64>().ok()? as f64 / 1e6)
}

pub fn safe_name(name: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"[^A-Za-z0-9._-]+").unwrap());
    let cut = |s: &str| s.trim_matches(['.', '_', ' ']).to_string();
    let first = cut(&re.replace_all(name, "_"));
    let s = cut(&first.chars().take(60).collect::<String>());
    if s.is_empty() { "clip".into() } else { s }
}

/// <videos>/DLSS5-Autopilot/<game>-<UTC yyyymmdd-hhmmss>Z.mp4.
/// Err("ValueError") outside 0 <= now < year 3001 (gmtime on Windows stops there).
pub fn out_path(videos: &str, name: &str, now: i64) -> Result<String, &'static str> {
    if !(0..32_503_680_000).contains(&now) {
        return Err("ValueError");
    }
    let (y, mo, d, h, mi, s) = pytime::gmtime(now);
    let file = format!("{}-{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}Z.mp4", safe_name(name));
    Ok(pjoin(&pjoin(&pathlib_str(videos), FOLDER), &file))
}
