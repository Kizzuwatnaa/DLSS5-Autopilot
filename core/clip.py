"""Before/after clip: a short MP4 of the game with DLSS 5 on, off, on.

The still-image comparison (compare.py) needs two screenshots and a steady
camera; a clip shows the switch itself. ffmpeg records the game's window
(the whole main screen when no window is found), and while it records this
module presses ReShade's effect toggle key (ReShade.ini [INPUT] KeyEffects,
Scroll Lock by default) at one third and two thirds of the clip. The label
"DLSS 5 on" / "DLSS 5 off" is burned in by the same ffmpeg filtergraph, on
ffmpeg's own clock: no frame passes through Python.

Capture is Desktop Duplication (ddagrab) with one copy to system memory for
the label, encoded on the GPU (NVENC). Measured on an RTX 4060 Ti, 1080p:
ddagrab + bgra into NVENC kept a steady 60 fps at a quarter of one core;
gdigrab dropped to 48 fps for twice the CPU. gdigrab and libx264 are only
the fallbacks for a machine where Desktop Duplication or NVENC refuses.

ffmpeg itself is the one the video features already fetch (video.py,
tools/ffmpeg.exe beside the player); no download of its own.
"""
from __future__ import annotations

import json
import math
import os
import re
import shutil
import subprocess
import threading
import time
from pathlib import Path

from .reshade_ini import Ini

DEFAULT_SECONDS = 20
# The in-game probe add-on asks for a clip by writing this file next to the
# game's exe: {"seconds": 20, "utc": <unix time it was written>}. It must
# write a temporary name and rename it, so a poll never reads half a file.
REQUEST = "dlss5-clip-request.json"
# A request older than this is left over from an earlier session (the tool
# was not running when it was written): recording now would surprise.
REQUEST_MAX_AGE = 120
# ...and one from the future by more than clock jitter is not ours either.
REQUEST_SKEW = 5
MIN_SECONDS = 3
MAX_SECONDS = 120
FPS = 60
# ReShade's default effect toggle: Scroll Lock (VK_SCROLL).
DEFAULT_VK = 0x91
ON, OFF = "DLSS 5 on", "DLSS 5 off"
FOLDER = "DLSS5-Autopilot"
FONT = "segoeuib.ttf"
NO_FFMPEG = ("ffmpeg was not found - open the video player page once and fetch "
             "ffmpeg there (one download), or put ffmpeg.exe on PATH")
NOT_BOUND = ("ReShade's effect toggle key is not bound - set one in ReShade's "
             "settings tab (Effect toggle key)")


class ClipError(Exception):
    pass


# --------------------------------------------------------------- pure parts
def effect_key(spec: str | None) -> tuple[int, bool, bool, bool]:
    """ReShade's "vk,ctrl,shift,alt" -> (vk, ctrl, shift, alt).

    Read the way compare.key_name reads KeyScreenshot: missing or unreadable
    means the default; 0 means the user unbound it (record() refuses then,
    pressing nothing is not a clip). A VK outside a byte is not a key
    SendInput can press, so that is the default as well.
    """
    if not spec:
        return DEFAULT_VK, False, False, False
    parts = [s.strip() for s in spec.split(",")]
    try:
        vk = int(parts[0])
    except ValueError:
        return DEFAULT_VK, False, False, False
    if not 0 <= vk <= 255:
        return DEFAULT_VK, False, False, False
    flags = [f not in ("", "0") for f in parts[1:4]]
    flags += [False] * (3 - len(flags))
    return vk, flags[0], flags[1], flags[2]


def read_effect_key(game_dir: Path) -> tuple[int, bool, bool, bool]:
    return effect_key(Ini.load(Path(game_dir) / "ReShade.ini").get("INPUT", "KeyEffects"))


def _seconds_ok(v) -> bool:
    if isinstance(v, bool) or not isinstance(v, (int, float)):
        return False
    # math.isfinite() on a huge int raises; an int is finite anyway
    return (not isinstance(v, float) or math.isfinite(v)) and MIN_SECONDS <= v <= MAX_SECONDS


def parse_request(text: str, now: int) -> float | None:
    """The clip length a request file asks for, None when it asks for nothing
    usable: not a JSON object, seconds out of range, utc missing, stale or
    ahead of `now`. A missing "seconds" means the default."""
    try:
        data = json.loads(text.lstrip("\ufeff"))
    except (ValueError, RecursionError):
        return None
    if not isinstance(data, dict):
        return None
    s = data.get("seconds", DEFAULT_SECONDS)
    utc = data.get("utc")
    if not _seconds_ok(s):
        return None
    if isinstance(utc, bool) or not isinstance(utc, (int, float)) \
            or (isinstance(utc, float) and not math.isfinite(utc)):
        return None
    if not now - REQUEST_MAX_AGE <= utc <= now + REQUEST_SKEW:
        return None
    return float(s)


def timeline(seconds: float) -> list[tuple[float, float, bool]]:
    """(start, end, effect on) for the three parts of a clip: on, off, on."""
    if not _seconds_ok(seconds):
        raise ValueError(f"seconds must be between {MIN_SECONDS} and {MAX_SECONDS}")
    s = float(seconds)
    a, b = s / 3, s * 2 / 3
    return [(0.0, a, True), (a, b, False), (b, s, True)]


def toggles(seconds: float) -> list[float]:
    """When to press the toggle key, in seconds of ffmpeg's own clock."""
    return [seg[0] for seg in timeline(seconds)[1:]]


def font_arg(windir: str) -> str:
    """drawtext's fontfile for Windows' own Segoe UI Bold, filter-escaped.

    Without a fontfile drawtext asks fontconfig, which a static Windows
    build has no config for (it prints an error per filter)."""
    p = (windir.rstrip("\\/") + "/Fonts/" + FONT).replace("\\", "/")
    if "'" in p:
        return ""
    return "fontfile='" + p.replace(":", "\\:") + "':"


def label_filter(seconds: float, font: str = "") -> str:
    """One drawtext per part, each enabled on its own stretch of time.

    gte/lt rather than between(): between() includes both ends, so for one
    frame at each switch both labels would be drawn over each other."""
    out = []
    segs = timeline(seconds)
    for i, (a, b, on) in enumerate(segs):
        when = f"gte(t,{a:.3f})" + ("" if i == len(segs) - 1 else f"*lt(t,{b:.3f})")
        out.append(f"drawtext={font}text='{ON if on else OFF}':fontsize=h/22:"
                   f"fontcolor=white:borderw=3:bordercolor=black@0.8:"
                   f"x=w/40:y=h/28:enable='{when}'")
    return ",".join(out)


def region_for(rect: tuple[int, int, int, int],
               mons: list[tuple[int, int, int, int]],
               gdi: bool = False) -> tuple[int, tuple[int, int, int, int]] | None:
    """(monitor index, (x, y, w, h)) to capture a window's client rect.

    rect is (left, top, right, bottom) on the desktop; mons as
    video.monitors() gives them, primary first - the index ddagrab's
    output_idx is given, as video.capture_command does. The rect is cut to
    the monitor holding its centre and made even (NVENC and yuv420p want
    even sizes). ddagrab's offsets are from the monitor's corner; gdigrab's
    from the virtual desktop's. None when nothing of it is on a monitor.
    """
    if not mons:
        return None
    l, t, r, b = rect
    cx, cy = (l + r) // 2, (t + b) // 2
    idx = next((i for i, m in enumerate(mons) if m[0] <= cx < m[2] and m[1] <= cy < m[3]), None)
    if idx is None:
        return None
    m = mons[idx]
    l, t, r, b = max(l, m[0]), max(t, m[1]), min(r, m[2]), min(b, m[3])
    w, h = (r - l) & ~1, (b - t) & ~1
    if w < 64 or h < 64:
        return None
    if gdi:
        ox, oy = min(x[0] for x in mons), min(x[1] for x in mons)
        return idx, (l - ox, t - oy, w, h)
    return idx, (l - m[0], t - m[1], w, h)


NVENC_MAX_W = 4096
NVENC_FIT = f",scale='min(iw,{NVENC_MAX_W})':-2"


def ffmpeg_command(ffmpeg: str, out: str, seconds: float, *, dda: bool = True,
                   nvenc: bool = True, output_idx: int = 0,
                   region: tuple[int, int, int, int] | None = None,
                   font: str = "") -> list[str]:
    """The whole recording as one ffmpeg run: grab, label, encode.

    -progress on stdout every 0.1 s is how record() knows ffmpeg's clock,
    so the key presses land where the labels switch."""
    cmd = [ffmpeg, "-hide_banner", "-nostdin", "-v", "error", "-y",
           "-progress", "pipe:1", "-stats_period", "0.1"]
    if dda:
        grab = f"ddagrab=output_idx={output_idx}:framerate={FPS}:dup_frames=1"
        if region:
            x, y, w, h = region
            grab += f":offset_x={x}:offset_y={y}:video_size={w}x{h}"
        # one copy to system memory: drawtext works on CPU frames
        cmd += ["-f", "lavfi", "-i", grab + ",hwdownload,format=bgra"]
        vf = f"fps={FPS}," + label_filter(seconds, font)
    else:
        cmd += ["-f", "gdigrab", "-framerate", str(FPS), "-draw_mouse", "1"]
        if region:
            x, y, w, h = region
            cmd += ["-offset_x", str(x), "-offset_y", str(y), "-video_size", f"{w}x{h}"]
        cmd += ["-i", "desktop"]
        vf = label_filter(seconds, font)
    cmd += ["-t", f"{float(seconds):.3f}"]
    if nvenc:
        # bgra straight into NVENC: the colour conversion happens on the GPU
        # (half the CPU of a format=nv12 filter, measured). H.264 NVENC
        # takes at most 4096 pixels across: a 32:9 window (5120x1440) is
        # scaled to that width, its aspect kept and the height even.
        cmd += ["-vf", vf + NVENC_FIT, "-c:v", "h264_nvenc", "-preset", "p4", "-cq", "21"]
    else:
        cmd += ["-vf", vf + ",format=yuv420p", "-c:v", "libx264", "-preset", "veryfast", "-crf", "20"]
    return cmd + ["-movflags", "+faststart", out]


def progress_time(line: str) -> float | None:
    """Seconds recorded so far from one -progress line, None for others."""
    m = re.fullmatch(r"out_time_us=([0-9]{1,15})", line.strip())
    return int(m.group(1)) / 1e6 if m else None


def safe_name(name: str) -> str:
    s = re.sub(r"[^A-Za-z0-9._-]+", "_", name).strip("._ ")[:60].strip("._ ")
    return s or "clip"


def out_path(videos: Path, name: str, now: int) -> Path:
    """<videos>/DLSS5-Autopilot/<game>-<UTC yyyymmdd-hhmmss>Z.mp4"""
    if isinstance(now, bool) or not isinstance(now, int) or not 0 <= now < 32503680000:
        raise ValueError("time out of range")
    stamp = time.strftime("%Y%m%d-%H%M%S", time.gmtime(now))
    return Path(videos) / FOLDER / f"{safe_name(name)}-{stamp}Z.mp4"


# ------------------------------------------------------------- the machine
def find_ffmpeg() -> Path | None:
    """The video player's tools/ffmpeg.exe (set up or default folder), else PATH."""
    from . import prefs, video
    for d in (prefs.get(video.PREF_KEY), video.default_dir()):
        if d:
            p = video.tools_dir(Path(d)) / video.FFMPEG
            if p.is_file():
                return p
    p = shutil.which("ffmpeg")
    return Path(p) if p else None


def _works(ff: Path, args: list[str]) -> bool:
    from . import child
    try:
        return child.run([str(ff), "-hide_banner", "-nostdin", "-v", "error", *args,
                          "-frames:v", "1", "-f", "null", "-"],
                         capture_output=True, timeout=15,
                         creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0)).returncode == 0
    except Exception:
        return False


def can_nvenc(ff: Path) -> bool:
    # the encoder list names NVENC on every build; only an encode proves a GPU
    return _works(ff, ["-f", "lavfi", "-i", "color=c=black:s=256x256:d=0.1", "-c:v", "h264_nvenc"])


def can_dda(ff: Path, output_idx: int = 0) -> bool:
    return _works(ff, ["-f", "lavfi", "-i", f"ddagrab=output_idx={output_idx},hwdownload,format=bgra"])


def find_window(target: Path) -> int | None:
    """The biggest visible window of a process running from `target` (an exe,
    or any exe inside a folder)."""
    import ctypes
    import ctypes.wintypes as w
    u, k = ctypes.windll.user32, ctypes.windll.kernel32
    target = Path(target)
    is_exe = target.suffix.lower() == ".exe"
    want = os.path.normcase(os.path.abspath(target))
    best: tuple[int, int] | None = None

    def image(pid: int) -> str:
        h = k.OpenProcess(0x1000, False, pid)  # PROCESS_QUERY_LIMITED_INFORMATION
        if not h:
            return ""
        try:
            buf = ctypes.create_unicode_buffer(1024)
            n = w.DWORD(1024)
            return buf.value if k.QueryFullProcessImageNameW(h, 0, buf, ctypes.byref(n)) else ""
        finally:
            k.CloseHandle(h)

    @ctypes.WINFUNCTYPE(ctypes.c_bool, w.HWND, w.LPARAM)
    def cb(h, _l):
        nonlocal best
        if not u.IsWindowVisible(h) or u.IsIconic(h):
            return True
        pid = w.DWORD()
        u.GetWindowThreadProcessId(h, ctypes.byref(pid))
        img = os.path.normcase(image(pid.value))
        if img and (img == want if is_exe else img.startswith(want.rstrip("\\") + "\\")):
            r = w.RECT()
            u.GetClientRect(h, ctypes.byref(r))
            area = (r.right - r.left) * (r.bottom - r.top)
            if area >= 320 * 200 and (best is None or area > best[1]):
                best = (int(h), area)
        return True
    u.EnumWindows(cb, 0)
    return best[0] if best else None


def client_rect(hwnd: int) -> tuple[int, int, int, int]:
    import ctypes
    import ctypes.wintypes as w
    u = ctypes.windll.user32
    r, p = w.RECT(), w.POINT(0, 0)
    u.GetClientRect(hwnd, ctypes.byref(r))
    u.ClientToScreen(hwnd, ctypes.byref(p))
    return p.x, p.y, p.x + r.right, p.y + r.bottom


def press(vk: int, ctrl: bool = False, shift: bool = False, alt: bool = False) -> None:
    """The key (with its modifiers) down and up through SendInput: ReShade
    sees it in the foreground window's own input, like a real press."""
    import ctypes
    import ctypes.wintypes as w

    class KI(ctypes.Structure):
        _fields_ = [("wVk", w.WORD), ("wScan", w.WORD), ("dwFlags", w.DWORD),
                    ("time", w.DWORD), ("dwExtraInfo", ctypes.c_size_t)]

    class INPUT(ctypes.Structure):
        # the union's biggest member is MOUSEINPUT; pad KEYBDINPUT up to it
        _fields_ = [("type", w.DWORD), ("ki", KI), ("pad", ctypes.c_byte * 8)]

    u = ctypes.windll.user32
    mods = [m for m, on in ((0x11, ctrl), (0x10, shift), (0x12, alt)) if on]
    seq = [(m, 0) for m in mods] + [(vk, 0), (vk, 2)] + [(m, 2) for m in reversed(mods)]
    for code, flags in seq:
        i = INPUT(type=1, ki=KI(wVk=code, wScan=u.MapVirtualKeyW(code, 0), dwFlags=flags))
        u.SendInput(1, ctypes.byref(i), ctypes.sizeof(INPUT))
        time.sleep(0.03)


def record(target: Path, seconds: float = DEFAULT_SECONDS, videos: Path | None = None,
           on_log=None) -> Path:
    """Record a clip of the game at `target` (its exe or folder): effect on,
    off, on. Returns the MP4's path. Raises ClipError or ValueError.

    The game should be running with DLSS 5 on; its window is brought to the
    front, because ReShade only sees keys sent to the foreground window.
    """
    from . import child, video
    say = on_log or (lambda *_: None)
    target = Path(target)
    game_dir = target.parent if target.suffix.lower() == ".exe" else target
    at = toggles(seconds)
    key = read_effect_key(game_dir)
    if key[0] == 0:
        raise ClipError(NOT_BOUND)
    ff = find_ffmpeg()
    if ff is None:
        raise ClipError(NO_FFMPEG)
    mons = video.monitors()
    hwnd = find_window(target)
    plan = None
    if hwnd:
        import ctypes
        ctypes.windll.user32.SetForegroundWindow(hwnd)
        time.sleep(0.3)
    else:
        say("no window of the game found - recording the whole main screen")
    idx = 0
    if hwnd:
        plan = region_for(client_rect(hwnd), mons)
        idx = plan[0] if plan else 0
    dda = can_dda(ff, idx)
    if not dda and hwnd:
        plan = region_for(client_rect(hwnd), mons, gdi=True)
    nvenc = can_nvenc(ff)
    say(f"capture: {'Desktop Duplication' if dda else 'GDI'}, "
        f"{'NVENC' if nvenc else 'libx264'}")
    out = out_path(videos or Path.home() / "Videos", game_dir.name if target.suffix.lower() != ".exe"
                   else target.stem, int(time.time()))
    out.parent.mkdir(parents=True, exist_ok=True)
    cmd = ffmpeg_command(str(ff), str(out), seconds, dda=dda, nvenc=nvenc,
                         output_idx=plan[0] if plan else 0,
                         region=plan[1] if plan else None,
                         font=font_arg(os.environ.get("WINDIR", r"C:\Windows")))
    p = child.popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                    creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    timer = threading.Timer(float(seconds) + 30, p.kill)
    timer.start()
    err: list[str] = []
    threading.Thread(target=lambda: err.extend(p.stderr), daemon=True).start()
    pressed = 0
    try:
        for line in p.stdout:
            t = progress_time(line)
            if t is not None and pressed < len(at) and t >= at[pressed]:
                press(*key)
                pressed += 1
        p.wait()
    finally:
        timer.cancel()
        # never leave the game with its effects off
        if pressed % 2:
            press(*key)
    if p.returncode != 0 or not out.is_file():
        tail = "".join(err).strip().splitlines()[-1:] or [f"exit code {p.returncode}"]
        raise ClipError(f"ffmpeg stopped: {tail[0]}")
    if pressed < len(at):
        say("the clip ended before the effect was switched - it shows one state only")
    say(f"clip -> {out}")
    return out


def take_request(game_dir: Path, now: int | None = None) -> float | None:
    """Read and remove the request file in `game_dir`; its clip length or None.

    Removed whatever it says, so a bad or stale request is not read again on
    every poll. A file that cannot be removed yet (the add-on still holds it)
    is left for the next poll."""
    p = Path(game_dir) / REQUEST
    try:
        raw = p.read_bytes()
        p.unlink()
    except OSError:
        return None
    return parse_request(raw.decode("utf-8", "replace"),
                         int(time.time()) if now is None else now)


def poll(target: Path, on_log=None) -> Path | None:
    """The watcher's one step: when the game at `target` (exe or folder) has
    asked for a clip, record it and return the MP4's path; None otherwise.
    Cheap enough to call once a second; record() blocks for the clip's
    length plus a second or two, so call it off the Tk thread."""
    target = Path(target)
    game_dir = target.parent if target.suffix.lower() == ".exe" else target
    seconds = take_request(game_dir)
    if seconds is None:
        return None
    return record(target, seconds, on_log=on_log)
