r"""Tk window vs the egui window, same gallery, same size, side by side.

    python compare.py                      every case and state
    python compare.py --case 1.5 --state menu
    python compare.py --out <folder>       default: %TEMP%\dlss5-ui-compare

Per case (scale, client size) and state it starts tk_gallery.py (the real
core.ui Shell) and ui-preview.exe, each as its own process, waits for that
process's window, captures it with PrintWindow(PW_RENDERFULLCONTENT) - the
window's own pixels, never the screen, so nothing else on the desktop can be
in a file (_tools/shot.py, the memory note "look at the window") - and
stops the process it started (by the pid it got back, nothing else).

The Tk dialog is three windows (the main one, a dimming scrim and the
card); the capture of that process puts the card and the dim over the main
window where Windows has them, so the pair compares like with like.

Writes <out>/<case>/<state>-tk.png, -rs.png, -pair.png and <out>/index.html.

    python compare.py --pages [--case 1.0] [--state installing] [--out DIR] [--rerecord]

The real windows: tk_pages.py (Python's core.ui App, sandboxed) against
ui-pages.exe (the egui window over the fake backend). record.py first runs
the Python App through the states with recorders on the core calls and
writes the fixture ui-pages answers from, so both windows show the same
library, prefs and machine (default out: %TEMP%/dlss5-ui-compare-pages).
Each process walks the same state script; at every {"capture": name} it
writes <name>.ready and waits for <name>.done, and this script captures
that process's windows by pid in between. The calls the fixture could not
answer are listed in <out>/unanswered-<case>.json (the walk failures of
both sides in walk-failures-<case>.txt); --rerecord asks Python those
questions too.
"""
from __future__ import annotations

import argparse
import ctypes
import html
import json
import os
# test and capture windows open off the screens and never take focus
# (_tools/offscreen.py, ui/src/app.rs); DLSS5_OFFSCREEN=0 shows them
os.environ.setdefault("DLSS5_OFFSCREEN", "1")
import struct
import subprocess
import sys
import time
import zlib
from ctypes import wintypes
from pathlib import Path

HERE = Path(__file__).resolve().parent
RUST = HERE.parents[2]
PREVIEW = RUST / "target" / "release" / "ui-preview.exe"
PAGES = RUST / "target" / "release" / "ui-pages.exe"
CASES = (
    (1.0, (1400, 900), "1080p at 100%"),
    (1.5, (1880, 990), "1440p at 150% (drawn in a 1080p screen's room)"),
    (2.0, (1880, 990), "4K at 200% (drawn in a 1080p screen's room)"),
    (3.5, (1880, 990), "4K at 350% (drawn in a 1080p screen's room)"),
)
STATES = ("base", "hover", "menu", "toast", "log", "dialog", "scrolled")
POS = (10, 10)

user32 = ctypes.WinDLL("user32")
gdi32 = ctypes.WinDLL("gdi32")
vp = ctypes.c_void_p
user32.GetWindowDC.restype = gdi32.CreateCompatibleDC.restype = vp
gdi32.CreateCompatibleBitmap.restype = gdi32.SelectObject.restype = vp
user32.GetWindowRect.argtypes = [vp, ctypes.POINTER(wintypes.RECT)]
user32.GetWindowDC.argtypes = [vp]
gdi32.CreateCompatibleDC.argtypes = [vp]
gdi32.CreateCompatibleBitmap.argtypes = [vp, ctypes.c_int, ctypes.c_int]
gdi32.SelectObject.argtypes = [vp, vp]
user32.PrintWindow.argtypes = [vp, vp, ctypes.c_uint]
gdi32.GetDIBits.argtypes = [vp, vp, ctypes.c_uint, ctypes.c_uint, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_uint]
gdi32.DeleteObject.argtypes = gdi32.DeleteDC.argtypes = [vp]
user32.ReleaseDC.argtypes = [vp, vp]
user32.GetWindowThreadProcessId.argtypes = [vp, ctypes.POINTER(wintypes.DWORD)]
user32.IsWindowVisible.argtypes = [vp]
user32.GetWindowTextLengthW.argtypes = [vp]
user32.GetWindowTextW.argtypes = [vp, ctypes.c_wchar_p, ctypes.c_int]
user32.SetForegroundWindow.argtypes = [vp]
user32.GetWindowLongW.argtypes = [vp, ctypes.c_int]
user32.GetWindowLongW.restype = ctypes.c_long
WS_EX_LAYERED = 0x80000
user32.GetClientRect.argtypes = [vp, ctypes.POINTER(wintypes.RECT)]
user32.ClientToScreen.argtypes = [vp, ctypes.POINTER(wintypes.POINT)]
EnumProc = ctypes.WINFUNCTYPE(wintypes.BOOL, vp, wintypes.LPARAM)
user32.EnumWindows.argtypes = [EnumProc, wintypes.LPARAM]


class Img:
    def __init__(self, w, h, rgb: bytearray):
        self.w, self.h, self.rgb = w, h, rgb

    @staticmethod
    def blank(w, h, c=(32, 32, 32)):
        return Img(w, h, bytearray(bytes(c) * (w * h)))

    def paste(self, other: "Img", x: int, y: int):
        for row in range(other.h):
            ty = y + row
            if not 0 <= ty < self.h:
                continue
            x0, x1 = max(0, x), min(self.w, x + other.w)
            if x1 <= x0:
                continue
            s = (row * other.w + (x0 - x)) * 3
            d = (ty * self.w + x0) * 3
            self.rgb[d:d + (x1 - x0) * 3] = other.rgb[s:s + (x1 - x0) * 3]

    def dim(self, x, y, w, h, keep: float):
        lut = bytes(int(i * keep) for i in range(256))
        for row in range(max(0, y), min(self.h, y + h)):
            a, b = (row * self.w + max(0, x)) * 3, (row * self.w + min(self.w, x + w)) * 3
            self.rgb[a:b] = bytes(self.rgb[a:b]).translate(lut)

    def save_rgb(self, path: Path):
        path.write_bytes(struct.pack("<II", self.w, self.h) + bytes(self.rgb))

    @staticmethod
    def load_rgb(path: Path) -> "Img":
        b = path.read_bytes()
        w, h = struct.unpack("<II", b[:8])
        return Img(w, h, bytearray(b[8:]))

    def png(self, path: Path):
        raw = bytearray()
        stride = self.w * 3
        for y in range(self.h):
            raw.append(0)
            raw += self.rgb[y * stride:(y + 1) * stride]

        def chunk(tag, data):
            return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
        path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", self.w, self.h, 8, 2, 0, 0, 0))
                         + chunk(b"IDAT", zlib.compress(bytes(raw), 6)) + chunk(b"IEND", b""))


def rect_of(hwnd):
    r = wintypes.RECT()
    user32.GetWindowRect(hwnd, ctypes.byref(r))
    return r.left, r.top, r.right - r.left, r.bottom - r.top


def client_of(hwnd):
    """The client area: screen position and size."""
    r = wintypes.RECT()
    user32.GetClientRect(hwnd, ctypes.byref(r))
    p = wintypes.POINT(0, 0)
    user32.ClientToScreen(hwnd, ctypes.byref(p))
    return p.x, p.y, r.right - r.left, r.bottom - r.top


def capture(hwnd, flags: int = 2) -> Img:
    """PrintWindow into a DIB: this window's own pixels. flags 2 is
    PW_RENDERFULLCONTENT (needed for the egui swap chain); 0 is the plain
    WM_PRINT a GDI window like Tk's answers. With PW_CLIENTONLY (1) only the
    client area is taken (client_of gives its size and place)."""
    _x, _y, w, h = client_of(hwnd) if flags & 1 else rect_of(hwnd)
    src = user32.GetWindowDC(hwnd)
    mem = gdi32.CreateCompatibleDC(src)
    bmp = gdi32.CreateCompatibleBitmap(src, w, h)
    gdi32.SelectObject(mem, bmp)
    try:
        if not user32.PrintWindow(hwnd, mem, flags):
            raise RuntimeError("PrintWindow refused this window")
        info = ctypes.create_string_buffer(struct.pack("<IiiHHIIiiII", 40, w, -h, 1, 32, 0, w * h * 4, 0, 0, 0, 0))
        buf = ctypes.create_string_buffer(w * h * 4)
        gdi32.GetDIBits(mem, bmp, 0, h, buf, info, 0)
        raw = buf.raw
        rgb = bytearray(w * h * 3)
        rgb[0::3], rgb[1::3], rgb[2::3] = raw[2::4], raw[1::4], raw[0::4]
        return Img(w, h, rgb)
    finally:
        gdi32.DeleteObject(bmp)
        gdi32.DeleteDC(mem)
        user32.ReleaseDC(hwnd, src)


def windows_of(pid: int):
    """Visible top-level windows of this process, top of the z-order first."""
    out = []

    @EnumProc
    def cb(hwnd, _l):
        p = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(p))
        if p.value == pid and user32.IsWindowVisible(hwnd):
            n = user32.GetWindowTextLengthW(hwnd)
            buf = ctypes.create_unicode_buffer(n + 1)
            user32.GetWindowTextW(hwnd, buf, n + 1)
            out.append((hwnd, buf.value))
        return True
    user32.EnumWindows(cb, 0)
    return out


def grab(proc: subprocess.Popen, settle: float, want_extra: bool) -> Img:
    """Wait for the process's titled window, let it settle, capture it and
    whatever other windows it has over it (the Tk dialog)."""
    end = time.monotonic() + 40
    main = None
    while time.monotonic() < end and main is None:
        if proc.poll() is not None:
            raise RuntimeError(f"the process ended (code {proc.returncode})")
        titled = [h for h, t in windows_of(proc.pid) if t.startswith("DLSS 5 Autopilot")]
        # the main window is the biggest one: the Tk dialog's card carries the same title
        main = max(titled, key=lambda h: rect_of(h)[2] * rect_of(h)[3]) if titled else None
        time.sleep(0.1)
    if main is None:
        raise RuntimeError("no window")
    time.sleep(settle)
    if want_extra:
        end = time.monotonic() + 5
        while time.monotonic() < end and len(windows_of(proc.pid)) < 3:
            time.sleep(0.1)
        time.sleep(0.5)
    main = max((h for h, _t in windows_of(proc.pid)), key=lambda h: rect_of(h)[2] * rect_of(h)[3])
    img = capture(main)
    mx, my, mw, mh = rect_of(main)
    # everything above the main window, bottom-most first
    above = [h for h, _t in windows_of(proc.pid) if h != main]
    for h in reversed(above):
        x, y, w, hh = rect_of(h)
        if w >= mw * 0.6 and hh >= mh * 0.6:
            img.dim(x - mx, y - my, w, hh, 0.45)          # the scrim, alpha 0.55
        else:
            img.paste(capture(h), x - mx, y - my)
    return img


def run_one(cmd, env, settle, extra) -> Img:
    proc = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    try:
        return grab(proc, settle, extra)
    finally:
        proc.kill()          # only the process this script started
        try:
            proc.wait(10)
        except subprocess.TimeoutExpired:
            pass


def side_by_side(a: Img, b: Img, gap=24) -> Img:
    out = Img.blank(a.w + b.w + gap, max(a.h, b.h), (255, 0, 255))
    out.paste(a, 0, 0)
    out.paste(b, a.w + gap, 0)
    return out


def difference(a: Img, b: Img) -> float:
    """Mean absolute difference per channel over the common area, 0..255."""
    w, h = min(a.w, b.w), min(a.h, b.h)
    tot = 0
    step = 4
    n = 0
    for y in range(0, h, step):
        ra = a.rgb[(y * a.w) * 3:(y * a.w + w) * 3:3 * step]
        rb = b.rgb[(y * b.w) * 3:(y * b.w + w) * 3:3 * step]
        tot += sum(abs(p - q) for p, q in zip(ra, rb))
        n += len(ra)
    return tot / max(1, n)


def page(out: Path, rows, title="Tk window vs egui window",
         note="Each pair: the same gallery page, the same client size and scale, captured with PrintWindow "
              "(our windows only)."):
    cells = []
    for case, label, state, d in rows:
        base = f"{case}/{state}"
        cells.append(
            f'<section><h2>{html.escape(label)} &middot; {state}</h2>'
            f'<p>mean difference {d:.1f} / 255 &middot; <a href="{base}-tk.png">tk</a> &middot; '
            f'<a href="{base}-rs.png">egui</a></p>'
            f'<div class="pair"><figure><img src="{base}-tk.png" loading="lazy"><figcaption>Tk</figcaption></figure>'
            f'<figure><img src="{base}-rs.png" loading="lazy"><figcaption>egui</figcaption></figure></div></section>')
    (out / "index.html").write_text(
        "<!doctype html><meta charset=utf-8><title>Tk vs egui</title>"
        "<style>:root{color-scheme:dark}body{background:#0a0b0d;color:#ece9e2;font:14px Consolas,monospace;margin:16px}"
        "h2{font-size:15px;margin:28px 0 4px}p{color:#8c929b;margin:0 0 8px}a{color:#e6ac50}"
        ".pair{display:grid;grid-template-columns:1fr 1fr;gap:8px}figure{margin:0}img{width:100%;height:auto;"
        "image-rendering:auto;border:1px solid #23272d}figcaption{color:#5a6069}</style>"
        f"<h1>{html.escape(title)}</h1><p>{html.escape(note)}</p>" + "".join(cells), encoding="utf8")


# ---------------------------------------------------------------- the real windows
# The library (tk_pages.LIBRARY): 0 Half-Life 2 DX9 32-bit, 1 Cyberpunk 2077
# DX12 installed (feeder), 2 The Witcher 3 DX11 installed (optiscaler),
# 3 Doom Eternal Vulkan, 4 Quake III Arena OpenGL 32-bit, 5 Apex Legends DX11
# with EasyAntiCheat, 6 a long name, 7 Elden Ring DX12.
STATES_EMPTY = [{"wait": 2500}, {"capture": "library-empty"}, {"quit": True}]
STATES = [
    {"wait": 3000}, {"capture": "library-full"},
    {"click": "search", "kind": "Field"}, {"type": "the"}, {"wait": 700}, {"capture": "library-filtered"},
    {"type": "zzz"}, {"wait": 700}, {"capture": "library-filtered-empty"},
    {"key": "Escape"}, {"wait": 400},
    {"open": 3}, {"wait": 1800}, {"capture": "game-vulkan"},
    {"open": 0}, {"wait": 1800}, {"capture": "game-dx9-32"},
    {"open": 4}, {"wait": 1800}, {"capture": "game-opengl"},
    {"open": 5}, {"wait": 1800}, {"capture": "game-anticheat"},
    {"open": 6}, {"wait": 1800}, {"capture": "game-long-name"},
    {"open": 1}, {"wait": 1800}, {"capture": "game-installed-feeder"},
    {"open": 2}, {"wait": 1800}, {"capture": "game-installed-optiscaler"},
    {"open": 7}, {"wait": 1800}, {"capture": "game-dx12"},
    # ui-pages clicks a control where it is, scrolled out of view or not: scroll first (350%)
    {"wheel": "games", "kind": "Button", "dy": 4}, {"wait": 600},
    {"click": "settings", "kind": "Button"}, {"wait": 900}, {"capture": "settings"},
    {"click": "settings", "kind": "Button"}, {"wait": 500},
    {"mode": "install:hold"}, {"click": "install", "kind": "Button"}, {"wait": 1500}, {"capture": "installing"},
    {"mode": "release"}, {"until": "details", "ms": 15000}, {"wait": 1200}, {"capture": "result"},
    {"mode": "install:fail"}, {"click": "install", "kind": "Button"}, {"wait": 2500}, {"capture": "failed"},
    {"page": "dlss"}, {"wait": 2500}, {"capture": "dlss"},
    {"page": "video"}, {"wait": 1200}, {"capture": "video"},
    {"page": "remix"}, {"wait": 1500}, {"capture": "remix"},
    {"page": "vr"}, {"wait": 1200}, {"capture": "vr"},
    {"open": 1}, {"wait": 1800}, {"wheel": "games", "kind": "Button", "dy": 4}, {"wait": 600},
    {"click": "before / after", "kind": "Link"}, {"wait": 2500}, {"capture": "compare"},
    {"key": "Escape", "side": "rs"}, {"close_windows": True}, {"wait": 600},
    # ui-pages answers its questions itself unless told to ask (reportui::ask returns at once)
    {"answer": None, "side": "rs"},
    {"click": "nav_help"}, {"wait": 600}, {"click": "report a bug", "kind": "MenuRow"}, {"wait": 2000},
    {"capture": "report-questions"},
    {"answer": False, "side": "rs"},
    {"quit": True},
]


def kill(proc: subprocess.Popen) -> None:
    """Stop the process this script started (its pid, nothing else)."""
    if proc.poll() is None:
        proc.kill()
    try:
        proc.wait(10)
    except subprocess.TimeoutExpired:
        pass


def main_window(pid: int):
    titled = [h for h, t in windows_of(pid) if t.startswith("DLSS 5 Autopilot")]
    hs = titled or [h for h, _t in windows_of(pid)]
    return max(hs, key=lambda h: rect_of(h)[2] * rect_of(h)[3]) if hs else None


def grab_pid(pid: int, main, flags: int = 2) -> Img:
    """The main window, with the process's windows above it pasted where
    Windows has them; a layered one (the Tk dialog's scrim) is a dim. Only
    the main window's client area: the frames differ (Tk's plain PrintWindow
    draws a classic frame, egui's a DWM one) and say nothing about the pages."""
    img = capture(main, flags | 1)
    mx, my, _mw, _mh = client_of(main)
    above = [h for h, _t in windows_of(pid) if h != main]
    for h in reversed(above):
        x, y, w, hh = rect_of(h)
        if w < 8 or hh < 8:
            continue
        if user32.GetWindowLongW(h, -20) & WS_EX_LAYERED:
            img.dim(x - mx, y - my, w, hh, 0.45)
        else:
            try:
                img.paste(capture(h, flags), x - mx, y - my)
            except RuntimeError:
                pass
    return img


def walk(cmd, out: Path, tag: str, timeout=480) -> dict:
    """Run one window through its script, capturing at every <name>.ready. {state: Img}."""
    out.mkdir(parents=True, exist_ok=True)
    for f in list(out.glob("*.ready")) + list(out.glob("*.done")):
        f.unlink()
    log = open(out.parent / f"{tag}.log.txt", "w", encoding="utf8", errors="replace")
    proc = subprocess.Popen(cmd, stdout=log, stderr=subprocess.STDOUT)
    shots, main = {}, None
    end = time.monotonic() + timeout
    try:
        while time.monotonic() < end and proc.poll() is None:
            ready = sorted(out.glob("*.ready"), key=lambda p: p.stat().st_mtime)
            if not ready:
                time.sleep(0.05)
                continue
            name = ready[0].stem
            own = out / f"{name}.rgb"
            if own.is_file():
                # tk_pages captured itself, on its own Tk thread: a PrintWindow from this
                # process now and then left Tk blocked inside one event for good (the
                # walk stalled after a capture with mainloop never returning)
                try:
                    shots[name] = Img.load_rgb(own)
                except Exception as e:
                    print(f"  {tag} {name}: unreadable capture: {e}")
                own.unlink()
                ready[0].unlink()
                (out / f"{name}.done").write_bytes(b"")
                continue
            time.sleep(0.35)                      # the frame after the step is on screen
            if main is None or not user32.IsWindowVisible(main):
                main = main_window(proc.pid)
            if main is not None:
                try:
                    shots[name] = grab_pid(proc.pid, main, 2)
                except Exception as e:
                    print(f"  {tag} {name}: capture failed: {e}")
            ready[0].unlink()
            (out / f"{name}.done").write_bytes(b"")
        if proc.poll() is None:
            print(f"  {tag}: still running after {timeout} s, stopped")
    finally:
        kill(proc)
        log.close()
    return shots


def pages_main(a) -> int:
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    if not PAGES.is_file():
        print(f"build it first: cargo build --release -p dlss5-ui ({PAGES})")
        return 2
    rec = out / "rec"
    states, empty = out / "states.json", out / "states-empty.json"
    states.write_text(json.dumps(STATES, indent=1), encoding="utf8")
    empty.write_text(json.dumps(STATES_EMPTY, indent=1), encoding="utf8")
    if a.rerecord or not (rec / "fixture.json").is_file():
        cmd = [sys.executable, str(HERE / "record.py"), "--script", str(states), "--out", str(rec)]
        for c in sorted(out.glob("calls-*.json")):
            cmd += ["--calls", str(c)]
        print("recording the Python answers ...")
        r = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
        for line in r.stdout.strip().splitlines()[-8:]:
            print("  " + line)
        if not (rec / "fixture.json").is_file():
            return 2
    rows, missing, fails = [], {}, []
    for scale, (w, h), label in CASES:
        if a.case and abs(a.case - scale) > 1e-6:
            continue
        cdir = out / f"{int(scale * 100)}"
        cdir.mkdir(exist_ok=True)
        common = ["--scale", str(scale), "--size", f"{w}x{h}", "--pos", f"{POS[0]},{POS[1]}", "--frozen"]
        shots = {"tk": {}, "rs": {}}
        for run, tk_script, rs_script, fixture, extra in (
                ("empty", empty, empty, rec / "fixture-empty.json", ["--empty"]),
                ("main", states, rec / "rs-script.json", rec / "fixture.json", [])):
            wd = cdir / f"run-{run}"
            if a.only != "rs":
                shots["tk"].update(walk([sys.executable, str(HERE / "tk_pages.py"), "--script", str(tk_script),
                                         "--out", str(wd / "tk")] + common + extra, wd / "tk", "tk"))
                try:
                    fails += [f"{cdir.name} {run} tk: {f}" for f in
                              json.loads((wd / "tk" / "tk-report.json").read_text(encoding="utf8"))["failed"]]
                except Exception:
                    fails.append(f"{cdir.name} {run} tk: no report (the walk did not end)")
            if a.only != "tk":
                # the Tk walk may have changed the game folders; ui-pages reads them from disk
                subprocess.run([sys.executable, "-c", "import tk_pages; tk_pages.make_games()"], cwd=str(HERE),
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                calls = out / f"calls-{cdir.name}-{run}.json"
                shots["rs"].update(walk([str(PAGES), "--fixture", str(fixture), "--script", str(rs_script),
                                         "--out", str(wd / "rs"), "--calls", str(calls),
                                         "--report", str(wd / "rs-report.json"),
                                         "--scratch", str(wd / "rs-scratch")] + common, wd / "rs", "rs"))
                try:
                    fails += [f"{cdir.name} {run} rs: {f}" for f in
                              json.loads((wd / "rs-report.json").read_text(encoding="utf8"))["failed"]]
                except Exception:
                    fails.append(f"{cdir.name} {run} rs: no report (the window ended early)")
                try:
                    for c in json.loads(calls.read_text(encoding="utf8")):
                        if c and c[0] == "no_answer":
                            missing[c[1]] = missing.get(c[1], 0) + 1
                except Exception:
                    pass
        for state in [s["capture"] for s in STATES_EMPTY + STATES if "capture" in s]:
            if a.state and a.state != state:
                continue
            tk, rs = shots["tk"].get(state), shots["rs"].get(state)
            if tk:
                tk.png(cdir / f"{state}-tk.png")
            if rs:
                rs.png(cdir / f"{state}-rs.png")
            if tk and rs:
                side_by_side(tk, rs).png(cdir / f"{state}-pair.png")
                d = difference(tk, rs)
                rows.append((cdir.name, label, state, d))
                print(f"{label[:28]:28s} {state:26s} diff {d:5.1f}")
            else:
                print(f"{label[:28]:28s} {state:26s} missing:{'' if tk else ' tk'}{'' if rs else ' rs'}")
    tag = f"-{int(a.case * 100)}" if a.case else ""
    (out / f"walk-failures{tag}.txt").write_text("\n".join(fails), encoding="utf8")
    for f in fails[:30]:
        print("  " + f[:300])
    (out / f"unanswered{tag}.json").write_text(json.dumps(missing, indent=1, sort_keys=True), encoding="utf8")
    if missing:
        print("the fixture cannot answer:", ", ".join(sorted(missing)))
    # the index holds every case captured so far, not only this run's
    for cdir in {r[0] for r in rows}:
        f = out / cdir / "diffs.json"
        new = [r for r in rows if r[0] == cdir]
        done = {r[2] for r in new}
        try:
            old = [r for r in json.loads(f.read_text(encoding="utf8")) if r[2] not in done]
        except Exception:
            old = []
        f.write_text(json.dumps(old + new), encoding="utf8")    # a --state run keeps the other states
    rows = []
    for scale, _wh, _label in CASES:
        f = out / f"{int(scale * 100)}" / "diffs.json"
        if f.is_file():
            rows += [tuple(r) for r in json.loads(f.read_text(encoding="utf8"))]
    if rows:
        page(out, rows, "Tk App vs egui ui-pages",
             "Each pair: one state of the real window (the Python core.ui App in a sandbox / ui-pages over the "
             "recorded fixture), the same client size and scale, captured by pid with PrintWindow.")
        print(out / "index.html")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--case", type=float)
    ap.add_argument("--state")
    ap.add_argument("--out", default=os.path.join(os.environ.get("TEMP", "."), "dlss5-ui-compare"))
    ap.add_argument("--only", choices=("tk", "rs"))
    ap.add_argument("--pages", action="store_true", help="the real windows (tk_pages.py vs ui-pages.exe)")
    ap.add_argument("--rerecord", action="store_true", help="record the Python answers again first")
    a = ap.parse_args()
    if a.pages:
        if a.out == ap.get_default("out"):
            a.out = os.path.join(os.environ.get("TEMP", "."), "dlss5-ui-compare-pages")
        return pages_main(a)
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    if not PREVIEW.is_file():
        print(f"build it first: cargo build --release -p dlss5-ui ({PREVIEW})")
        return 2
    env = dict(os.environ)
    env["DLSS5_UI_SCRATCH"] = str(out / "scratch")
    rows = []
    for scale, (w, h), label in CASES:
        if a.case and abs(a.case - scale) > 1e-6:
            continue
        cdir = out / f"{int(scale * 100)}"
        cdir.mkdir(exist_ok=True)
        for state in STATES:
            if a.state and a.state != state:
                continue
            args = ["--scale", str(scale), "--size", f"{w}x{h}", "--pos", f"{POS[0]}x{POS[1]}", "--state", state]
            tk_png, rs_png = cdir / f"{state}-tk.png", cdir / f"{state}-rs.png"
            try:
                if a.only != "rs":
                    tk = run_one([sys.executable, str(HERE / "tk_gallery.py")] + args, env, 1.2, state == "dialog")
                    tk.png(tk_png)
                if a.only != "tk":
                    rs = run_one([str(PREVIEW)] + args, env, 1.5, False)
                    rs.png(rs_png)
                if a.only is None:
                    side_by_side(tk, rs).png(cdir / f"{state}-pair.png")
                    d = difference(tk, rs)
                    rows.append((cdir.name, label, state, d))
                    print(f"{label:52s} {state:9s} diff {d:5.1f}  {cdir / (state + '-pair.png')}")
            except Exception as e:
                print(f"{label} {state}: {e}")
    if rows:
        page(out, rows)
        print(out / "index.html")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
