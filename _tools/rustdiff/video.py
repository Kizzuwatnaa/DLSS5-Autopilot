r"""core/video.py against the port: the portable ini (BOM, CRLF/CR/LF, blank
lines, [Commands2] rebinding, a second [Settings], bytes that are not
UTF-8, a folder where the file goes), the release resolvers and the
player/yt-dlp/deno/ffmpeg/processor setup on hand-made GitHub answers and
real zips (a top folder or none, ../ members, missing members, an empty
asset list, a 404, a listing that is not a dict), ffprobe's answer,
process()'s command lines and NRPROG progress, yt-dlp's output, the camera
list, the webcam/screen/window capture decisions, the window feed loop, the
feed log's stamps, and the window calls.

A question is a list of steps on one module state, in its own side folder
(games.side) on a fake network (rustdiff.net.FakeNet), fake programs
("procs" for each child.popen, "runs" for each child.run), a fake clock and
fake threads ("alive"), and a fake user32/kernel32 ("desk"). Nothing is
started and nothing is fetched. The answer is every step's result, what
was said and shown as progress, the log, every program start / sleep /
thread / window call in order, the URLs asked for, and every byte left.
"""
from __future__ import annotations

import builtins
import ctypes
import ctypes.wintypes as w
import hashlib
import io
import json
import math
import subprocess
import sys
import threading
import time
import types
import urllib.request
import zipfile
from pathlib import Path

from core import child, net, sources, video

from . import make_pe
from .games import game_json, mark, side, world
from .net import FakeNet

LONG = 4096


def _mk(cls: str) -> BaseException:
    if cls == "TimeoutExpired":
        return subprocess.TimeoutExpired("x", 3)
    return getattr(builtins, cls)()


def _hv(x) -> int:
    if hasattr(x, "value"):
        x = x.value
    if x is None:
        return 0
    x = int(x)
    return x - 2**64 if x >= 2**63 else x


class _Stdin:
    def __init__(self, p):
        self.p = p
        self.writes = 0

    def write(self, b):
        sp = self.p.spec
        if sp.get("write_err") and self.writes >= sp.get("writes_ok", 0):
            raise _mk(sp["write_err"])
        self.writes += 1

    def close(self):
        self.p.ev.append({"close": self.p.pid})


class _Proc:
    def __init__(self, ev, i, spec, kw):
        self.ev, self.spec = ev, spec
        self.pid = spec.get("pid", 100 + i)
        self.polls = 0
        out = bytes.fromhex(spec.get("out", "")).replace(b"{side}", _ROOT[0].encode())
        if kw.get("text"):
            self.stdout = io.TextIOWrapper(io.BytesIO(out), encoding=kw.get("encoding"), errors=kw.get("errors"))
        else:
            self.stdout = io.BytesIO(out)
        self.stderr = io.BytesIO(bytes.fromhex(spec.get("err", "")))
        self.stdin = _Stdin(self)
        self.returncode = None

    def poll(self):
        p = self.spec.get("poll")
        if not p:
            return None
        x = p[min(self.polls, len(p) - 1)]
        self.polls += 1
        return x

    def wait(self, timeout=None):
        if timeout is not None:
            self.ev.append({"wait": self.pid})
            if self.spec.get("wait_err"):
                raise _mk(self.spec["wait_err"])
        self.returncode = self.spec.get("rc", 0)
        return self.returncode

    def kill(self):
        self.ev.append({"kill": self.pid})
        if self.spec.get("kill_err"):
            raise _mk(self.spec["kill_err"])


_ROOT = [""]     # the side folder "{side}" in a program's output stands for


class _World:
    """The fake programs, clock, threads and desktop of one question."""

    def __init__(self, req: dict):
        self.ev: list = []
        self.procs = req.get("procs") or []
        self.runs = req.get("runs") or []
        self.np = self.nr = 0
        self.t = 1000.0
        self.alive = req.get("alive", True)
        d = req.get("desk") or {}
        self.mons = d["monitors"] if "monitors" in d else [[0, 0, 2560, 1440]]
        self.order = d["windows"] if "windows" in d else []
        self.wins = {x["h"]: x for x in (self.order or [])}
        self.finds = d.get("find") or []
        self.nfind = 0
        self.alive_n = d.get("is_window", 1000)
        self.nalive = 0
        self.iconic = set(d.get("iconic") or [])
        self.frames = d.get("frames") or []
        self.nframe = 0
        world_ = self

        class Rec:
            def __call__(self, *a):
                world_.ev.append({"pos": [_hv(x) for x in a]})
        self.SetWindowPos = Rec()

    # --- child
    def popen(self, args, **kw):
        i = self.np
        self.np += 1
        spec = self.procs[i] if i < len(self.procs) else {}
        cwd = kw.get("cwd")
        self.ev.append({"popen": [mark(a) for a in args], "cwd": mark(cwd) if cwd is not None else None})
        if spec.get("popen_err"):
            raise _mk(spec["popen_err"])
        return _Proc(self.ev, i, spec, kw)

    def run(self, args, **kw):
        t = kw.get("timeout")
        self.ev.append({"run": [mark(a) for a in args], "timeout": float(t) if t is not None else None})
        i = self.nr
        self.nr += 1
        spec = self.runs[i] if i < len(self.runs) else {}
        if spec.get("exc"):
            raise _mk(spec["exc"])
        return types.SimpleNamespace(stdout=spec.get("stdout"), stderr=spec.get("stderr"),
                                     returncode=spec.get("rc", 0))

    # --- the clock
    def sleep(self, s):
        self.ev.append({"sleep": float(s)})
        self.t += s

    def monotonic(self):
        return self.t

    # --- user32
    def SetProcessDPIAware(self):
        pass

    def EnumDisplayMonitors(self, a, b, cb, lp):
        if self.mons is None:
            raise OSError
        for m in self.mons:
            cb(0, 0, ctypes.pointer(w.RECT(*m)), 0)

    def EnumWindows(self, cb, lp):
        if self.order is None:
            raise OSError
        for x in self.order:
            cb(x["h"], 0)

    def IsWindowVisible(self, h):
        x = self.wins.get(_hv(h))
        return bool(x) and x.get("visible", True)

    def GetWindowTextLengthW(self, h):
        x = self.wins.get(_hv(h))
        return len(x.get("title", "").encode("utf-16-le")) // 2 if x else 0

    def GetWindowTextW(self, h, buf, n):
        x = self.wins.get(_hv(h))
        buf.value = (x.get("title", "") if x else "")[:max(n - 1, 0)]

    def GetWindowRect(self, h, ref):
        r = ref._obj
        x = self.wins.get(_hv(h))
        r.left, r.top, r.right, r.bottom = (x.get("rect") or [0, 0, 0, 0]) if x else (0, 0, 0, 0)

    def IsWindow(self, h):
        self.nalive += 1
        return self.nalive <= self.alive_n

    def IsIconic(self, h):
        return _hv(h) in self.iconic

    def ShowWindow(self, h, cmd):
        self.ev.append({"show": [_hv(h), cmd]})

    def FindWindowW(self, cls, name):
        if not self.finds:
            return 0
        x = self.finds[min(self.nfind, len(self.finds) - 1)]
        self.nfind += 1
        return x

    def GetWindowThreadProcessId(self, h, ref):
        x = self.wins.get(_hv(h))
        ref._obj.value = x.get("pid", 0) if x else 0

    def SetForegroundWindow(self, h):
        self.ev.append({"fg": _hv(h)})

    def keybd_event(self, vk, scan, flags, extra):
        self.ev.append({"key": [vk, scan, flags]})

    def Sleep(self, ms):
        self.ev.append({"ksleep": ms})

    def grab(self, hwnd):
        if not self.frames:
            return 0, 0, b""
        f = self.frames[min(self.nframe, len(self.frames) - 1)]
        self.nframe += 1
        return f[0], f[1], bytes.fromhex(f[2])


def _thread_class(wd: _World):
    class FakeThread:
        def __init__(self, target=None, daemon=None, **kw):
            self.target = target

        def start(self):
            if self.target.__name__ == "pump":
                try:
                    self.target()           # process()'s stderr reader, in place
                except Exception:
                    pass                    # a dead pump thread
            else:
                wd.ev.append({"spawn": self.target.__name__})

        def is_alive(self):
            return wd.alive

        def join(self, timeout=None):
            pass
    return FakeThread


def _fl(x):
    return x if math.isfinite(x) else repr(x)


def _rl(r):
    return None if r is None else list(r)


def _shorten(out: dict) -> dict:
    for f in out.get("files") or []:
        h = f[1]
        if isinstance(h, str) and len(h) > LONG:
            f[1] = f"sha:{hashlib.sha256(h.encode()).hexdigest()[:16]}:{len(h) // 2}"
    return out


def _consts():
    v = video
    return {
        "PLAYER": v.PLAYER, "PLAYER_EXE": v.PLAYER_EXE, "INI": v.INI, "YTDLP": v.YTDLP, "TOOLS": v.TOOLS,
        "PREF_KEY": v.PREF_KEY, "MPC_API": v.MPC_API, "YTDLP_API": v.YTDLP_API,
        "SETTINGS": [list(x) for x in v.SETTINGS.items()], "TOGGLE_KEY": v.TOGGLE_KEY,
        "UNBIND": [list(x) for x in v.UNBIND_COMMANDS.items()], "FFMPEG_API": v.FFMPEG_API,
        "FFMPEG_ASSET": v.FFMPEG_ASSET, "FFMPEG_DIRECT": v.FFMPEG_DIRECT, "FFMPEG": v.FFMPEG,
        "FFPROBE": v.FFPROBE, "DOWNLOADS": v.DOWNLOADS, "PROCESSOR_API": v.PROCESSOR_API,
        "PROCESSOR_ASSET": v.PROCESSOR_ASSET, "PROCESSOR_LATEST": v.PROCESSOR_LATEST,
        "PROCESSOR_DIR": v.PROCESSOR_DIR, "PROCESSOR_EXE": v.PROCESSOR_EXE, "PROCESSED": v.PROCESSED,
        "STYLES": [list(x) for x in v.STYLES.items()], "SCALES": [list(x) for x in v.SCALES.items()],
        "DENO_API": v.DENO_API, "DENO_ASSET": v.DENO_ASSET, "DENO": v.DENO, "YTDLP_CONF": v.YTDLP_CONF,
        "WEBCAM_PORT": v.WEBCAM_PORT, "WEBCAM_URL": v.WEBCAM_URL, "SCREEN_PREFIX": v.SCREEN_PREFIX,
        "WINDOW_PREFIX": v.WINDOW_PREFIX, "SPLIT": v.SPLIT, "PW_RENDERFULLCONTENT": v.PW_RENDERFULLCONTENT,
        "WINDOW_CLASS": v.WINDOW_CLASS, "CHECKLIST": list(v.CHECKLIST),
    }


def _call(s: dict, say, prog):
    fn = s["fn"]
    f = s.get("folder", "")
    P = Path(f)
    if fn == "consts":
        return _consts()
    if fn == "default_dir":
        return mark(str(video.default_dir()))
    if fn == "is_player":
        return video.is_player(P)
    if fn == "tools_dir":
        return mark(str(video.tools_dir(P)))
    if fn == "has_processor":
        return video.has_processor(P)
    if fn == "has_ffmpeg":
        return video.has_ffmpeg(P)
    if fn == "looks_like_url":
        return video.looks_like_url(s.get("text"))
    if fn == "clipboard_url":
        t = s.get("text")

        class Root:
            def clipboard_get(self):
                if t is None:
                    raise RuntimeError("CLIPBOARD selection doesn't exist")
                return t
        return mark(video.clipboard_url(Root()))
    if fn == "write_ini":
        return video._write_ini(P)
    if fn == "resolve_player":
        return list(video.resolve_player())
    if fn == "resolve_ytdlp":
        return list(video.resolve_ytdlp())
    if fn == "prepare":
        return game_json(video.prepare(P, on_prog=prog, on_log=say))
    if fn == "ensure_deno":
        r = video.ensure_deno(P, on_prog=prog, on_log=say)
        return None if r is None else mark(str(r))
    if fn == "ensure_ffmpeg":
        return mark(str(video.ensure_ffmpeg(P, on_prog=prog, on_log=say)))
    if fn == "ensure_processor":
        return mark(str(video.ensure_processor(P, on_prog=prog, on_log=say)))
    if fn == "as_game":
        return game_json(video.as_game(P))
    if fn == "known":
        g = video.known()
        return None if g is None else game_json(g)
    if fn == "launch":
        return video.launch(P, s.get("target", ""))
    if fn == "play_url":
        return video.play_url(P, s.get("url", ""))
    if fn == "probe":
        wd, ht, fps, n = video._probe(P, Path(s.get("src", "")))
        return [str(wd), str(ht), _fl(fps), str(n)]
    if fn == "process":
        return mark(str(video.process(P, Path(s.get("src", "")), s.get("scale", "native"), s.get("style", 0),
                                      s.get("intensity", 1.0), on_prog=prog, on_log=say)))
    if fn == "download":
        return mark(str(video.download(P, s.get("url", ""), on_prog=prog, on_log=say,
                                       full_quality=s.get("full", False))))
    if fn == "list_cameras":
        return [mark(x) for x in video.list_cameras(P)]
    if fn == "start_webcam":
        return video.start_webcam(P, s.get("camera", ""), s.get("size", ""), s.get("fps", 30)).pid
    if fn == "stop_webcam":
        return video.stop_webcam()
    if fn == "start_screen":
        p = video.start_screen(P, s.get("target", ""), s.get("fps", 30))
        return None if p is None else p.pid
    if fn == "capture_frames_sent":
        return video.capture_frames_sent()
    if fn == "state":
        return [video._webcam_proc.pid if video._webcam_proc is not None else None,
                video._window_feed is not None]
    if fn == "feed_frames_since":
        n, mv = video.feed_frames_since(P, s.get("t0", 0.0))
        return [str(n), mv]
    if fn == "monitors":
        return [list(m) for m in video.monitors()]
    if fn == "list_screens":
        return [mark(x) for x in video.list_screens()]
    if fn == "split_layout":
        a, b = video.split_layout(tuple(s["mon"]))
        return [list(a), list(b)]
    if fn == "plan_capture":
        r, i, p, o = video.plan_capture(s.get("target", ""))
        return [_rl(r), i, _rl(p), o]
    if fn == "capture_command":
        reg = s.get("region")
        return [mark(x) for x in video.capture_command(Path(s.get("ff", "")), s.get("target", ""), s.get("fps", 30),
                                                        s.get("gpu", True), tuple(reg) if reg else None,
                                                        s.get("idx", 0))]
    if fn == "window_pipe_command":
        return [mark(x) for x in video.window_pipe_command(Path(s.get("ff", "")), s.get("w", 0), s.get("h", 0),
                                                            s.get("fps", 30), s.get("gpu", True))]
    if fn == "monitor_of":
        return list(video._monitor_of(tuple(s["rect"])))
    if fn == "rect":
        return list(video._rect(s.get("h", 0)))
    if fn == "move":
        return video._move(s.get("h", 0), tuple(s["rect"]), s.get("topmost", False))
    if fn == "player_hwnd":
        return video._player_hwnd(s.get("pid", 0), s.get("timeout", 8.0))
    if fn == "toggle_nr":
        return video.toggle_nr()
    if fn == "unpark":
        return video._unpark_player()
    if fn == "feed_run":
        lines: list = []
        feed = video._WindowFeed(Path(s.get("ff", "")), s.get("hwnd", 0), s.get("fps", 30), log=lines.append)
        feed._run()                 # an exception here is the step's answer
        n = feed.frames
        feed.stop()
        return {"frames": n, "fps": feed.fps, "log": [mark(x) for x in lines]}
    raise KeyError(fn)


def _step(s, say, prog):
    try:
        return {"ok": _call(s, say, prog)}
    except Exception as e:      # an uncaught exception is an answer too
        return {"err": type(e).__name__, "msg": mark(str(e))}


def _reset():
    video._webcam_proc = None
    video._window_feed = None
    video._watch_gen = 0
    video._windows_by_title.clear()


def py_answer(req: dict):
    if req["op"] != "steps":
        return {"err": "unknown op"}
    with side(req) as (r, box):
        root = Path(r["dir"]) / "py"
        _ROOT[0] = str(root)
        wd = _World(r)
        fake = FakeNet(r.get("net"), r.get("default"))

        def sleep(s):
            who = sys._getframe(1).f_globals.get("__name__", "")
            if who == "core.video":
                wd.sleep(s)
            elif who in ("core.net", "core.sources"):
                fake.sleep(s)
        saved = (urllib.request.urlopen, time.sleep, time.monotonic, net.CACHE, sources._API_CACHE,
                 sources.last_fallback, sources._CATALOG_CACHE, sources._NVIDIA_CACHE, child.popen, child.run,
                 threading.Thread, video._user32, video.grab_window, ctypes.windll)
        urllib.request.urlopen = fake.urlopen
        time.sleep = sleep
        time.monotonic = wd.monotonic
        net.CACHE = root / "cache"
        sources._API_CACHE = root / "api"
        sources.last_fallback = None
        sources._CATALOG_CACHE = sources._NVIDIA_CACHE = None
        child.popen, child.run = wd.popen, wd.run
        threading.Thread = _thread_class(wd)
        video._user32 = lambda: wd
        video.grab_window = wd.grab
        ctypes.windll = types.SimpleNamespace(user32=wd, kernel32=wd)
        _reset()
        say_l: list = []
        prog_l: list = []
        try:
            with world(r) as (lines, _p):
                steps = [_step(s, lambda t: say_l.append(mark(t)), lambda p, t: prog_l.append([p, mark(t)]))
                         for s in r["steps"]]
            box["a"] = {"steps": steps, "say": say_l, "prog": prog_l,
                        "log": [[lv, mark(t)] for lv, t in lines if not t.startswith("inspected ")],
                        "events": wd.ev, "net": [c["url"] for c in fake.calls], "net_sleeps": fake.sleeps}
        finally:
            (urllib.request.urlopen, time.sleep, time.monotonic, net.CACHE, sources._API_CACHE,
             sources.last_fallback, sources._CATALOG_CACHE, sources._NVIDIA_CACHE, child.popen, child.run,
             threading.Thread, video._user32, video.grab_window, ctypes.windll) = saved
            _reset()
    # the deno line in yt-dlp.conf spells the folder with forward slashes
    fwd = str(root).replace("\\", "/").encode().hex()
    dbl = str(root).replace("\\", "\\\\").encode().hex()      # settings.json holds it JSON-escaped
    out = json.loads(json.dumps(box["out"]).replace(fwd, "{side}".encode().hex()).replace(dbl, "{side}".encode().hex()))
    return _shorten(out)


# ---------------------------------------------------------------- fixtures

def _zip(members: dict) -> bytes:
    b = io.BytesIO()
    with zipfile.ZipFile(b, "w", zipfile.ZIP_DEFLATED) as z:
        for n, data in members.items():
            if n.endswith("/"):
                z.writestr(zipfile.ZipInfo(n), b"")
            else:
                z.writestr(n, data)
    return b.getvalue()


def requests(base: Path, games: list[Path]):
    S = "{side}"
    PL = S + "\\player"
    qn = [0]

    def q(steps, files=(), attrs=(), **kw):
        qn[0] += 1
        r = {"op": "steps", "dir": str(base / f"q{qn[0]}"), "files": list(files), "attrs": list(attrs),
             "prefs": S + "\\settings.json", "steps": steps}
        r.update(kw)
        return r

    H = lambda b: b.hex()   # noqa: E731
    exe = make_pe(base / "_pe" / "mpc.exe", imports=["d3d11.dll", "kernel32.dll"]).read_bytes()
    MZ = b"MZ" + b"\0" * 62

    # --- constants, paths, links
    yield q([{"fn": "consts"}, {"fn": "default_dir"}])
    yield q([{"fn": "default_dir"}], env={"USERPROFILE": None, "HOMEDRIVE": "D:", "HOMEPATH": "\\u"})
    for fn in ("is_player", "tools_dir", "has_processor", "has_ffmpeg"):
        for files in ([], [["player/mpc-hc64.exe", ""]], [["player/mpc-hc64.exe/", ""]],
                      [["player/tools/ffmpeg.exe", ""]], [["player/tools/video2dlssnr/video2dlssnr.exe", ""],
                                                          ["player/tools/video2dlssnr/nvngx.dll_dlssnr.dll", ""]],
                      [["player/tools/video2dlssnr/video2dlssnr.exe", ""]]):
            yield q([{"fn": fn, "folder": PL}, {"fn": fn, "folder": PL + "/"}, {"fn": fn, "folder": S + "\\nope"}],
                    files)
    for t in (None, "", "http://x", "https://youtu.be/abc", "  HTTPS://YouTube.com/watch?v=1  ", "ftp://x",
              "https://a b", "https://" + "a" * 2039, "https://" + "a" * 2040, "https://\u0130" * 1, "\u00a0https://x\u3000",
              "https://" + "\u0130" * 1020, "https://" + "\u0130" * 1021, "http:/x", "HTTP://x\n", "https://x\ty"):
        yield q([{"fn": "looks_like_url", "text": t}, {"fn": "clipboard_url", "text": t}])

    # --- the ini
    inis = [b"", b"\xef\xbb\xbf", b"[Settings]\r\n", b"\xef\xbb\xbf[Settings]\r\nDSVidRen=0\r\nUpdaterAutoCheck=1\r\n",
            b"[Settings]\r\n\r\n\r\nYDLMaxHeight=720\r\nRememberWindowPos=0\r\nAutoZoom=1\r\nYDLExePath=C:\\x\r\n"
            b"[Commands2]\r\nCommandMod0=996 1 24 \"\" 5 0 0 0\r\nCommandMod1=997 1 25 \"\" 5 0 0 0\r\n"
            b"CommandMod2=996 1 0 \"\" 5 0 0 0\r\n",
            b"[Other]\nX=1\n", b"[SETTINGS]\r\r\n DSVidRen = 3 \n[commands2]\n  CommandMod5=996 3 36\n",
            b"[Settings]\nA=1\n[Settings]\nB=2\n", b"\xff\xfe[\x00S\x00", b"[Settings]\n\x80\x81=\xc3(\n",
            b"Key=1\n[Settings]", b"[Commands2]\nCommandMod0=996\nCommandMod1=996 1\nCommandMod2=996  1 24\n"
            b"CommandMod3 = 996 1 24\nCommandModX=995 1 24\n", "[Settings]\u2028DSVidRen=2\x85X=1\n".encode(),
            b"[Settings]=\n=\nDSVidRen\n", b"\r\r\r", b"[Settings]\n" + b"K=v\n" * 3000]
    for raw in inis:
        yield q([{"fn": "write_ini", "folder": PL}, {"fn": "write_ini", "folder": PL}],
                [["player/mpc-hc64.ini", H(raw)]])
    yield q([{"fn": "write_ini", "folder": PL}], [["player/", ""]])
    yield q([{"fn": "write_ini", "folder": PL}], [["player/mpc-hc64.ini/", ""]])
    yield q([{"fn": "write_ini", "folder": PL}], [["player/mpc-hc64.ini", H(b"[Settings]\n")]],
            [["player/mpc-hc64.ini", True, False]])
    yield q([{"fn": "write_ini", "folder": PL}], [["player/mpc-hc64.ini", H(b"[Settings]\n")]],
            [["player/mpc-hc64.ini", False, True]])
    yield q([{"fn": "write_ini", "folder": S + "\\nope"}])

    # --- releases, on a fake network
    def J(v):
        return {"body": json.dumps(v)}
    E404 = {"exc": {"cls": "HTTPError", "code": 404, "msg": "Not Found"}}
    MPC_Z = "https://dl.example/mpc.zip"
    YT = "https://dl.example/yt-dlp.exe"
    DZ = "https://dl.example/deno.zip"
    FZ = "https://dl.example/ffmpeg.zip"
    PZ = "https://dl.example/proc.zip"
    mpc_rel = J({"tag_name": "2.8.1", "assets": [{"name": "MPC-HC.2.8.1.x86.zip", "browser_download_url": "x"},
                                                {"name": "MPC-HC.2.8.1.X64.ZIP", "browser_download_url": MPC_Z}]})
    yt_rel = J({"tag_name": "2026.11.01", "assets": [{"name": "yt-dlp_x86.exe", "browser_download_url": "x"},
                                                    {"name": "yt-dlp.exe", "browser_download_url": YT}]})
    deno_rel = J({"tag_name": "v2.5", "assets": [{"name": video.DENO_ASSET, "browser_download_url": DZ}]})
    ff_rel = J({"assets": [{"name": video.FFMPEG_ASSET, "browser_download_url": FZ}]})
    proc_rel = J({"assets": [{"name": video.PROCESSOR_ASSET, "browser_download_url": PZ}]})
    for rel in (mpc_rel, J({}), J([]), J({"assets": []}), J({"assets": [{"name": 5}]}), J({"assets": ["x"]}),
                J({"assets": [{"name": "a-x64.zip"}]}), J({"assets": [{"browser_download_url": "u"}]}),
                J({"tag_name": 7, "assets": [{"name": "a-x64.zip", "browser_download_url": 9}]}),
                J({"assets": {"name": "x64.zip"}}), J({"assets": 5}), J({"assets": "x64.zip"}),
                {"body": "not json"}, E404, J({"assets": [{"name": "yt-dlp.exe", "browser_download_url": YT}]}),
                yt_rel, J({"tag_name": None, "assets": [{"name": "yt-dlp.exe", "browser_download_url": None}]})):
        yield q([{"fn": "resolve_player"}, {"fn": "resolve_ytdlp"}],
                net={video.MPC_API: rel, video.YTDLP_API: rel})

    mpc_top = _zip({"MPC-HC/": b"", "MPC-HC/mpc-hc64.exe": exe, "MPC-HC/Lang/x.dll": b"lang",
                    "MPC-HC/D3DCompiler_47.dll": MZ})
    mpc_flat = _zip({"mpc-hc64.exe": exe, "Shaders/a.hlsl": b"s"})
    mpc_dot = _zip({"MPC-HC/mpc-hc64.exe": exe, "MPC-HC/../../evil.txt": b"e"})
    mpc_abs = _zip({"C:/evil.txt": b"e", "mpc-hc64.exe": exe})
    mpc_noexe = _zip({"MPC-HC/readme.txt": b"r"})
    mpc_mixed = _zip({"a/mpc-hc64.exe": exe, "b/x": b"x"})
    mpc_dirs = _zip({"MPC-HC/": b"", "MPC-HC/sub/": b"", "MPC-HC/mpc-hc64.exe": exe})
    deno_z = _zip({"deno.exe": MZ + b"deno"})
    deno_none = _zip({"readme": b"x"})
    ff_z = _zip({"ffmpeg-master/bin/ffmpeg.exe": MZ + b"ff", "ffmpeg-master/bin/ffprobe.exe": MZ + b"fp",
                 "ffmpeg-master/doc/x": b"d"})
    ff_noprobe = _zip({"x/bin/ffmpeg.exe": MZ})
    proc_z = _zip({"rel/video2dlssnr.exe": MZ + b"v2", "rel/NVNGX.DLL_DLSSNR.DLL": MZ + b"fw", "rel/readme": b"r"})
    good_net = {video.MPC_API: mpc_rel, MPC_Z: {"hex": H(mpc_top)}, video.YTDLP_API: yt_rel, YT: {"hex": H(MZ + b"yt")},
                video.DENO_API: deno_rel, DZ: {"hex": H(deno_z)}, video.FFMPEG_API: ff_rel, FZ: {"hex": H(ff_z)},
                video.PROCESSOR_API: proc_rel, PZ: {"hex": H(proc_z)}}

    def nets(**over):
        n = dict(good_net)
        n.update(over)
        return {k: v for k, v in n.items() if v is not None}

    prep = [{"fn": "prepare", "folder": PL}, {"fn": "known"}]
    yield q(prep, net=nets())
    yield q(prep + [{"fn": "prepare", "folder": PL}], net=nets())
    for z in (mpc_flat, mpc_dot, mpc_abs, mpc_noexe, mpc_mixed, mpc_dirs, b"not a zip"):
        yield q(prep, net=nets(**{MPC_Z: {"hex": H(z)}}))
    yield q(prep, net=nets(**{MPC_Z: E404}))
    yield q(prep, net=nets(**{video.MPC_API: None}))
    for k in (video.YTDLP_API, YT, video.DENO_API, DZ):
        yield q(prep, net=nets(**{k: E404}))
    yield q(prep, net=nets(**{DZ: {"hex": H(deno_none)}}))
    yield q(prep, net=nets(**{video.DENO_API: J({"assets": []})}))
    yield q(prep, net=nets(**{video.DENO_API: J({"assets": [{"name": video.DENO_ASSET, "browser_download_url": ""}]})}))
    yield q(prep, [["player/mpc-hc64.exe", H(exe)], ["player/yt-dlp.exe", H(MZ + b"yt")],
                   ["player/tools/yt-dlp.exe", H(b"old")], ["player/tools/yt-dlp.conf", H(b"x")],
                   ["player/yt-dlp.conf", H(b"--format best\n--js-runtimes node\n")]], net=nets())
    yield q(prep, [["player/mpc-hc64.exe", H(exe)], ["player/tools/deno.exe", H(MZ)],
                   ["player/yt-dlp.conf", H(("--js-runtimes \"deno:" + str(base / f"q{qn[0] + 1}" / "py") + "\"").encode())]],
            net=nets())
    yield q(prep, [["player/mpc-hc64.exe", H(exe)], ["player/yt-dlp.exe", H(b"MZ")]], net=nets())
    yield q(prep, [["player/mpc-hc64.exe", H(exe)], ["player/tools", H(b"file")]], net=nets())
    yield q(prep, [["player/mpc-hc64.exe", H(exe)], ["player/yt-dlp.conf/", ""]], net=nets())
    yield q(prep, [["player/mpc-hc64.exe", H(exe)], ["player/yt-dlp.conf", H(b"\xff\xfe")]], net=nets())
    yield q(prep, [["player", H(b"file")]], net=nets())
    yield q(prep, [["player/mpc-hc64.exe", H(exe)], ["settings.json", H(b"[1]")]], net=nets())
    for pv in ('{"video_player_dir": 5}', '{"video_player_dir": ""}', '{"video_player_dir": "C:\\\\nope"}',
               '{"video_player_dir": [1]}', "[]", "{bad"):
        yield q([{"fn": "known"}, {"fn": "as_game", "folder": PL}], [["settings.json", H(pv.encode())],
                                                                     ["player/mpc-hc64.exe", H(exe)]])
    yield q([{"fn": "as_game", "folder": S + "\\nope"}])
    # this machine's game folders, only read: what as_game makes of a folder
    # without the player in it
    for g in games:
        yield q([{"fn": "as_game", "folder": str(g)}, {"fn": "is_player", "folder": str(g)},
                 {"fn": "has_ffmpeg", "folder": str(g)}, {"fn": "has_processor", "folder": str(g)}])

    for fn in ("ensure_ffmpeg", "ensure_processor"):
        base_files = [["player/nvngx_dlssnr.dll", "00"], ["player/nvngx_dlss.dll", "00"]]
        yield q([{"fn": fn, "folder": PL}, {"fn": fn, "folder": PL}], base_files, net=nets())
        for over in ({FZ: {"hex": H(ff_noprobe)}}, {video.FFMPEG_API: E404},
                     {video.FFMPEG_API: J({"assets": [{"name": "ffmpeg-n7-win64-gpl.zip", "browser_download_url": FZ},
                                                       {"name": "x-win64-lgpl.zip", "browser_download_url": "x"}]}),
                      video.FFMPEG_DIRECT: {"hex": H(b"no")}},
                     {video.FFMPEG_API: J({"assets": [{"name": "ffmpeg-win64-gpl-shared.zip", "browser_download_url": "x"}]}),
                      video.FFMPEG_DIRECT: {"hex": H(ff_z)}},
                     {video.FFMPEG_API: J({"assets": [{"name": 5}]}), video.FFMPEG_DIRECT: {"hex": H(ff_z)}},
                     {video.FFMPEG_API: J([1]), video.FFMPEG_DIRECT: {"hex": H(ff_z)}},
                     {video.FFMPEG_API: J({"assets": [{"name": video.FFMPEG_ASSET}]}), video.FFMPEG_DIRECT: {"hex": H(ff_z)}},
                     {video.FFMPEG_API: J({"assets": [{"name": video.FFMPEG_ASSET, "browser_download_url": ""}]}),
                      video.FFMPEG_DIRECT: {"hex": H(ff_z)}},
                     {video.PROCESSOR_API: E404, video.PROCESSOR_LATEST: {"hex": H(proc_z)}},
                     {video.PROCESSOR_API: J({"assets": "x"}), video.PROCESSOR_LATEST: {"hex": H(proc_z)}},
                     {PZ: {"hex": H(_zip({"readme": b"x"}))}}, {PZ: E404}):
            yield q([{"fn": fn, "folder": PL}], base_files, net=nets(**over))
        yield q([{"fn": fn, "folder": PL}], [], net=nets())
        yield q([{"fn": fn, "folder": PL}], base_files + [["player/tools/ffmpeg.exe", "00"]], net=nets())
        yield q([{"fn": fn, "folder": PL}], base_files + [["player/tools/ffmpeg.exe", "00"],
                                                          ["player/tools/ffprobe.exe", "00"]], net=nets())
        yield q([{"fn": fn, "folder": PL}], base_files + [["player/tools/ffmpeg.exe/", ""]], net=nets())
    yield q([{"fn": "ensure_deno", "folder": PL}], [["player/", ""]], net=nets())
    yield q([{"fn": "ensure_deno", "folder": S + "\\nope"}], net=nets())

    # --- programs: launch, ffprobe, process, yt-dlp, cameras
    yield q([{"fn": "launch", "folder": PL}, {"fn": "launch", "folder": PL, "target": "C:\\v.mkv"},
             {"fn": "play_url", "folder": PL, "url": "  https://youtu.be/x  "},
             {"fn": "play_url", "folder": PL, "url": "nope"}])
    yield q([{"fn": "launch", "folder": PL}], procs=[{"popen_err": "FileNotFoundError"}])
    probes = ["width=1920\nheight=1080\nr_frame_rate=30000/1001\nnb_frames=300\nduration=10.0\n",
              "width=1280\nheight=720\nr_frame_rate=25/1\nnb_frames=N/A\nduration=4.0\n",
              "width=1280\nheight=720\nr_frame_rate=24/1\nnb_frames=0\nduration=N/A\n",
              "width=1280\nheight=720\nr_frame_rate=24\nduration=2.5\n", "width=640\n", "height=1\n", "",
              "width=640\nheight=480\nr_frame_rate=0/0\n", "width=640\nheight=480\nr_frame_rate=30/\n",
              "width=640\nheight=480\nr_frame_rate=/1\n", "width=x\nheight=480\n", "width=640\nheight=N/A\n",
              "width=640\nheight=480\nr_frame_rate=inf/1\nduration=1\n", "width=640\nheight=480\nduration=nan\n",
              "width=640\nheight=480\nduration=1e400\n", "width=640\nheight=480\nr_frame_rate=1/3/9\n",
              "width= 64_0 \nheight=\u0664\u0668\u0660\nnb_frames=-5\nduration=0.5\n",
              "width=640\r\nheight=480\r\nwidth=320\r\nx=y=z\r\nnb_frames=\r\n",
              "width=640\x1cheight=480\u2028nb_frames=7\n", "width=640\nheight=480\nr_frame_rate=60/2\nduration=2.49\n",
              "width=640\nheight=480\nr_frame_rate=1/2\nduration=5\n"]
    for out in probes + [None]:
        yield q([{"fn": "probe", "folder": PL, "src": "C:\\v\\a.mp4"}], runs=[{"stdout": out, "stderr": "x"}])
    yield q([{"fn": "probe", "folder": PL, "src": "a.mp4"}], runs=[{"exc": "FileNotFoundError"}])

    proc_files = [["player/tools/video2dlssnr/video2dlssnr.exe", "00"],
                  ["player/tools/video2dlssnr/nvngx.dll_dlssnr.dll", "00"],
                  ["player/tools/ffmpeg.exe", "00"], ["player/tools/ffprobe.exe", "00"],
                  ["player/nvngx_dlssnr.dll", "00"], ["player/nvngx_dlss.dll", "00"]]
    good_probe = {"stdout": "width=1920\nheight=1080\nr_frame_rate=30/1\nnb_frames=300\n"}
    errs = [b"", b"NRPROG 10 25.0\nNRPROG 150 30.5\nNRPROG 300 60\n",
            b"env: driver 621\nNRPROG 0 0\nNRPROG 7 12.25\r\ndone: 300 frames\n\nERROR: no NGX\nlast\n",
            b"NRPROG 007 1.\nNRPROG x 1\nNRPROGs 1 1\nNRPROG 5 .\nmore\n",
            b"NRPROG 5 1.2.3\nafter\n", b"\xff\xfe bad bytes\nERROR one\nERROR two\nthree\n",
            b"NRPROG 1 3\nNRPROG 2 0.5", "\u00e9\u3000 x \u3000\n".encode()]
    for scale in ("native", "2x", "4K (3840 wide)", "nope"):
        for st, it in ((0, 1.0), (1, 0.5), (2, 2), (7, 1.0), (True, 0.25), (1.0, 1.5)):
            yield q([{"fn": "process", "folder": PL, "src": S + "\\v\\clip.mp4", "scale": scale, "style": st,
                      "intensity": it}], proc_files + [["player/processed/clip_nr.mp4", "00"],
                                                       ["player/processed/clip_nr_3840.mp4", "00"],
                                                       ["player/processed/clip_nr_3840.mp4", "00"]],
                    runs=[good_probe], procs=[{}, {"err": H(errs[1])}, {}])
    for i, e in enumerate(errs):
        for rc2, rc3, have in ((0, 0, True), (0, 1, True), (1, 0, True), (0, 0, False)):
            files = proc_files + ([["player/processed/clip_nr.mp4", "00"]] if have else [])
            yield q([{"fn": "process", "folder": PL, "src": "C:\\clip.mov", "scale": "native", "style": 0,
                      "intensity": 1.0}], files,
                    runs=[{"stdout": "width=640\nheight=360\nr_frame_rate=30/1\n" + ("nb_frames=10\n" if i % 2 else "")}],
                    procs=[{}, {"err": H(e), "rc": rc2}, {"rc": rc3, "err": H(b"enc: fail\r\nline2\n" if rc3 else b"")}])
    for runs in ([{"stdout": "width=641\nheight=361\nnb_frames=3\n"}], [{"stdout": "width=0\nheight=360\n"}],
                 [{"stdout": "width=-7\nheight=-3\n"}], [{"stdout": "nothing\n"}]):
        for scale in ("native", "2x", "4K (3840 wide)"):
            yield q([{"fn": "process", "folder": PL, "src": "C:\\c.mp4", "scale": scale}], proc_files, runs=runs,
                    procs=[{}, {}, {}])
    yield q([{"fn": "process", "folder": PL, "src": "C:\\c.mp4"}], proc_files, runs=[good_probe],
            procs=[{}, {"popen_err": "OSError"}])
    yield q([{"fn": "process", "folder": PL, "src": "C:\\c.mp4"}], proc_files + [["player/processed", "00"]],
            runs=[good_probe])
    yield q([{"fn": "process", "folder": PL, "src": "C:\\c.mp4", "style": "x"}], proc_files, runs=[good_probe])
    yield q([{"fn": "process", "folder": PL, "src": "C:\\c.mp4", "intensity": "x"}], proc_files, runs=[good_probe])
    yield q([{"fn": "process", "folder": PL, "src": "C:\\c.mp4"}], proc_files[:2], runs=[good_probe])

    dl_files = [["player/yt-dlp.exe", "00"], ["player/tools/ffmpeg.exe", "00"]]
    sv = "{side}\\player\\downloads\\T [id].mp4"
    outs = [b"[youtube] x: Downloading\n[download]   5.0% of 10MiB at 1MiB/s ETA 00:09\n"
            b"[download] 100% of 10MiB\n[Merger] Merging\n" + sv.encode() + b"\n",
            b"[download]  50.5%\r[download] 100.0%\r\n" + sv.encode() + b"\r\n",
            b"ERROR: [youtube] x: Video unavailable\nWARNING: y\n[info] z\n",
            b"plain\nlines\nonly\nhere\n", b"", b"[download] 1.2.3% bad\n",
            b"\xff\xfe[download]  9.9%\xff\n" + sv.encode() + b"\n",
            b"C:\\elsewhere\\x.mp4\n" + sv.replace("player\\downloads\\T [id]", "PLAYER\\DOWNLOADS\\T [ID]").encode()
            + b"\nno suffix\n",
            ("[download] \u0663.5% x\n").encode(), b"a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n",
            b"ERROR: one\nERROR: two\nERROR: three\n" + sv.encode() + b"\n"]
    for out in outs:
        for rc in (0, 1):
            for have in (True, False):
                files = dl_files + ([["player/downloads/T [id].mp4", "0011"]] if have else [])
                yield q([{"fn": "download", "folder": PL, "url": " https://youtu.be/x ", "full": rc == 1}], files,
                        procs=[{"out": H(out), "rc": rc}])
    yield q([{"fn": "download", "folder": PL, "url": "https://x"}], dl_files + [["player/downloads/T [id].mp4", ""]],
            procs=[{"out": H(sv.encode() + b"\n")}])
    yield q([{"fn": "download", "folder": PL, "url": "nope"}], dl_files)
    yield q([{"fn": "download", "folder": PL, "url": "https://x"}], dl_files[:1])
    yield q([{"fn": "download", "folder": PL, "url": "https://x"}], dl_files[1:])
    yield q([{"fn": "download", "folder": PL, "url": "https://x"}], dl_files + [["player/downloads", "00"]])
    yield q([{"fn": "download", "folder": PL, "url": "https://x"}], dl_files, procs=[{"popen_err": "OSError"}])

    cams = ['[dshow @ 0] "USB Camera" (video)\n[dshow @ 0]   Alternative name "@device"\n'
            '[dshow @ 0] "Mic" (audio)\n[dshow @ 0] "USB Camera" (video)\n"OBS Virtual"\u3000(video)\n',
            "", '"a" (video)"b" (video)\n', '""(video)\n"x"(video)\n"y"  \t(video)']
    for err in cams:
        for out in (None, '"Out Cam" (video)\n'):
            yield q([{"fn": "list_cameras", "folder": PL}], [["player/tools/ffmpeg.exe", "00"]],
                    runs=[{"stderr": err, "stdout": out}])
    yield q([{"fn": "list_cameras", "folder": PL}], [["player/tools/ffmpeg.exe", "00"]], runs=[{"exc": "TimeoutExpired"}])
    yield q([{"fn": "list_cameras", "folder": PL}])

    # --- webcam / screen / window capture
    ff_only = [["player/tools/ffmpeg.exe", "00"]]
    desk2 = {"monitors": [[1920, 0, 3840, 1080], [0, 0, 1920, 1080]], "find": [55]}
    for procs in ([{}], [{"poll": [1]}, {}], [{"poll": [1]}, {"poll": [None, 0]}], [{"poll": [1]}, {"poll": [2]}],
                  [{"popen_err": "OSError"}]):
        yield q([{"fn": "start_webcam", "folder": PL, "camera": "USB Cam", "size": "1280x720", "fps": 30},
                 {"fn": "state"}, {"fn": "stop_webcam"}, {"fn": "state"}], ff_only, procs=procs, desk=desk2)
    yield q([{"fn": "start_webcam", "folder": PL, "camera": "c"}])
    for d in (desk2, {"monitors": [[0, 0, 2560, 1440]]}, {"monitors": [[-1280, 0, 0, 1024], [0, 0, 1920, 1080]]},
              {"monitors": None}, {"monitors": []}, {"monitors": [[0, 0, 1001, 777]]},
              {"monitors": [[0, 0, 1920, 1080], [1920, 0, 3840, 1080], [0, -1080, 1920, 0]]}):
        for target in ("screen 1", "screen 2", "screen 3", "screen 0", "screen x", "screen  2 ", "screen -5",
                       "screen 99999999999999999999999"):
            for procs in ([{}, {}], [{"poll": [1]}, {}, {}], [{"poll": [1]}, {"poll": [1]}]):
                yield q([{"fn": "start_screen", "folder": PL, "target": target, "fps": 60}, {"fn": "state"},
                         {"fn": "stop_webcam"}], ff_only, procs=procs, desk=d)
            yield q([{"fn": "plan_capture", "target": target}], desk=d)
        yield q([{"fn": "monitors"}, {"fn": "list_screens"}], desk=d)
        for gpu in (True, False):
            for reg in (None, [10, 20, 640, 480]):
                for idx in (0, 1, 2, -1, -3, 9):
                    yield q([{"fn": "capture_command", "ff": S + "\\ff.exe", "target": "screen 1", "fps": 45,
                              "gpu": gpu, "region": reg, "idx": idx}], desk=d)
        for r in ([0, 0, 100, 100], [1900, 500, 100, 100], [-1000, 10, 50, 50], [5000, 5000, 3, 3], [-3, -3, -3, -3]):
            yield q([{"fn": "monitor_of", "rect": r}], desk=d)
    for mon in ([0, 0, 1920, 1080], [0, 0, 1921, 1081], [100, 50, 2660, 1490], [0, 0, 1, 1], [0, 0, -101, -51],
                [-1920, 0, 0, 1080], [5, 5, 5, 5]):
        yield q([{"fn": "split_layout", "mon": mon}])
    for gpu in (True, False):
        for wh in ((1920, 1080), (0, 0), (-2, 7)):
            yield q([{"fn": "window_pipe_command", "ff": "C:/t/ff.exe", "w": wh[0], "h": wh[1], "fps": 24, "gpu": gpu}])
    wins = [{"h": 11, "title": "Browser - YouTube", "rect": [0, 0, 1280, 720], "pid": 7},
            {"h": 12, "title": "tiny", "rect": [0, 0, 319, 720]},
            {"h": 13, "title": "short", "rect": [0, 0, 800, 199]},
            {"h": 14, "title": "hidden", "rect": [0, 0, 800, 600], "visible": False},
            {"h": 15, "title": "", "rect": [0, 0, 800, 600]},
            {"h": 16, "title": "Browser - YouTube", "rect": [0, 0, 900, 900]},
            {"h": 17, "title": "DLSS 5 Autopilot 2.1", "rect": [0, 0, 900, 900]},
            {"h": 18, "title": "Game \u00f6 \u0130", "rect": [-500, -500, 0, 0]},
            {"h": 19, "title": "Player", "rect": [100, 100, 1300, 900], "pid": 9}]
    yield q([{"fn": "list_screens"}, {"fn": "list_screens"}], desk={"windows": wins})
    yield q([{"fn": "list_screens"}], desk={"windows": None})
    yield q([{"fn": "list_screens"}], desk={"windows": None, "monitors": None})
    for d in ({"windows": wins}, {"windows": wins, "iconic": [11]}, {"windows": wins, "is_window": 0},
              {"windows": wins, "is_window": 1}):
        for alive in (True, False):
            yield q([{"fn": "list_screens"}, {"fn": "start_screen", "folder": PL, "target": "window: Browser - YouTube"},
                     {"fn": "state"}, {"fn": "capture_frames_sent"}, {"fn": "stop_webcam"}, {"fn": "state"}],
                    ff_only, desk=d, alive=alive)
    yield q([{"fn": "start_screen", "folder": PL, "target": "window: nope"}], ff_only, desk={"windows": wins})
    yield q([{"fn": "start_screen", "folder": PL, "target": "screen 1"}], desk=desk2)
    yield q([{"fn": "rect", "h": 19}, {"fn": "rect", "h": 1}, {"fn": "move", "h": 19, "rect": [1, 2, 3, 4]},
             {"fn": "move", "h": 19, "rect": [1, 2, 3, 4], "topmost": True}, {"fn": "unpark"}, {"fn": "toggle_nr"}],
            desk={"windows": wins, "find": [19]})
    for d in ({}, {"find": [19], "iconic": [19]}, {"find": [0]}):
        yield q([{"fn": "toggle_nr"}, {"fn": "unpark"}, {"fn": "stop_webcam"}], desk=d)
    for d in ({"windows": wins}, {"windows": wins, "find": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 77]},
              {"windows": [{"h": 21, "title": "p", "rect": [0, 0, 150, 150], "pid": 9}]},
              {"windows": [{"h": 21, "title": "p", "rect": [0, 0, 150, 150], "pid": 9},
                           {"h": 22, "title": "q", "rect": [0, 0, 300, 300], "pid": 9},
                           {"h": 23, "title": "r", "rect": [0, 0, 300, 300], "pid": 9}]}, {}):
        for pid, to in ((9, 8.0), (7, 8.0), (5, 1.0), (9, 0.0)):
            yield q([{"fn": "player_hwnd", "pid": pid, "timeout": to}], desk=d)

    # --- the window feed's loop
    F = lambda wd, ht, n=8: [wd, ht, "ab" * n]   # noqa: E731
    feeds = [
        ({"is_window": 4, "frames": [F(640, 360)]}, [{}]),
        ({"is_window": 6, "frames": [F(640, 360), F(640, 360), F(800, 600), F(800, 600)]}, [{}, {}]),
        ({"is_window": 5, "frames": [F(640, 360)], "iconic": [5]}, [{}]),
        ({"is_window": 5, "frames": [F(0, 0, 0), F(640, 360)]}, [{}]),
        ({"is_window": 5, "frames": [F(640, 360)]}, [{"write_err": "BrokenPipeError", "writes_ok": 0}, {}]),
        ({"is_window": 9, "frames": [F(640, 360)]}, [{"write_err": "OSError", "writes_ok": 2}, {}]),
        ({"is_window": 9, "frames": [F(640, 360)]}, [{"write_err": "ValueError", "writes_ok": 0},
                                                     {"write_err": "ValueError", "writes_ok": 0}]),
        ({"is_window": 9, "frames": [F(640, 360)]}, [{"write_err": "BrokenPipeError"}, {"popen_err": "OSError"}]),
        ({"is_window": 9, "frames": [F(640, 360)]}, [{"popen_err": "FileNotFoundError"}]),
        ({"is_window": 9, "frames": [F(640, 360)]}, [{"write_err": "KeyError"}]),
        ({"is_window": 3, "frames": [F(640, 360)]}, [{"wait_err": "TimeoutExpired"}]),
        ({"is_window": 0}, []),
        ({"is_window": 4, "frames": [F(640, 0), F(0, 360)]}, [{}, {}]),
    ]
    for d, procs in feeds:
        for fps in (30, 0, 1, 2, 90):
            yield q([{"fn": "feed_run", "ff": S + "\\t\\ff.exe", "hwnd": 5, "fps": fps}], desk=d, procs=procs)

    # --- the feed log
    import datetime as dt
    t_noon = dt.datetime(2026, 11, 20, 12, 0, 0).timestamp()
    t_late = dt.datetime(2026, 11, 20, 23, 59, 30).timestamp()
    t_early = dt.datetime(2026, 11, 21, 0, 0, 20).timestamp()
    logs = [b"12:00:01.5 frame 10 delivered\n12:00:02.123456 frame 40 delivered MV probe 12% non-zero\n"
            b"11:00:00.000 frame 999 delivered\n11:59:59.500 frame 50 delivered\n",
            b"23:59:40.000 frame 5 delivered\n00:00:10.000 frame 9 delivered\nMV probe 0% non-zero\n"
            b"00:00:11.0 MV probe 0% non-zero\n00:00:12.0 MV probe 3% non-zero x\n",
            b"\xff\xfe junk\r\n12:00:05.1\tframe 7 delivered\r\n12:00:05.1frame 8 delivered\n",
            b"25:00:00.0 frame 1 delivered\n", b"12:61:00.0 x\n", b"12:00:61.0 x\n",
            "\u0661\u0662:00:01.0 frame \u0663 delivered\n".encode(), b"",
            b"12:00:00.0  non-zero 5% non-zero MV probe\n12:00:00.0 frame 1 delivered frame 2 delivered\n",
            b"x 12:00:01.0 frame 3 delivered\n12:00:01. frame 4 delivered\n"]
    for lg in logs:
        for t0 in (t_noon, t_late, t_early, t_noon + 0.7):
            yield q([{"fn": "feed_frames_since", "folder": PL, "t0": t0}], [["player/dlss5-feed.log", H(lg)]])
    yield q([{"fn": "feed_frames_since", "folder": PL, "t0": t_noon}])
    yield q([{"fn": "feed_frames_since", "folder": PL, "t0": t_noon}], [["player/dlss5-feed.log/", ""]])


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
import contextlib  # noqa: E402
import re as _re  # noqa: E402

_NRPROG = rb"^NRPROG (\d+) ([\d.]+)"
_DOWNLOAD = r"\[download\]\s+([\d.]+)%(.*)"
_STAMP = r"(\d\d):(\d\d):(\d\d)\.(\d+)\s+(.*)"


def _fixed_probe(folder, src):
    out = child.run(
        [str(video.tools_dir(folder) / video.FFPROBE), "-v", "error", "-select_streams", "v:0",
         "-show_entries", "stream=width,height,r_frame_rate,nb_frames",
         "-show_entries", "format=duration", "-of", "default=noprint_wrappers=1",
         str(src)], capture_output=True, text=True,
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0)).stdout or ""
    d = dict(line.split("=", 1) for line in out.splitlines() if "=" in line)

    def whole(k):
        try:
            v = int(d[k])
        except (KeyError, ValueError):
            return None
        return v if v > 0 else None
    wd, ht = whole("width"), whole("height")
    if wd is None or ht is None:
        raise RuntimeError("ffprobe could not read the video")
    num, den = (d.get("r_frame_rate", "30/1").split("/") + ["1"])[:2]
    try:
        fps = float(num) / float(den or 1)
    except (ValueError, ZeroDivisionError):
        fps = 0.0
    if not (math.isfinite(fps) and fps > 0):
        fps = 30.0
    try:
        frames = int(d.get("nb_frames") or 0)
    except ValueError:
        frames = 0
    if frames <= 0:
        try:
            x = float(d.get("duration") or 0) * fps
        except ValueError:
            x = 0.0
        frames = round(x) if math.isfinite(x) else 0
    return wd, ht, fps, frames


def _fixed_known():
    d = video.prefs.get(video.PREF_KEY)
    if not isinstance(d, str):
        return None
    if d and video.is_player(Path(d)):
        return video.as_game(Path(d))
    return None


class _Guarded:
    """A compiled pattern whose match/search answers None when the number
    the caller float()s / the stamp it builds would not read."""

    def __init__(self, pat, ok):
        self.pat, self.ok = pat, ok

    def match(self, s, *a):
        m = self.pat.match(s, *a)
        return m if m is None or self.ok(m) else None

    def search(self, s, *a):
        m = self.pat.search(s, *a)
        return m if m is None or self.ok(m) else None

    def __getattr__(self, k):
        return getattr(self.pat, k)


def _in_range(m):
    return int(m.group(1)) <= 23 and int(m.group(2)) <= 59 and int(m.group(3)) <= 59


_GUARD = {_NRPROG: lambda m: _floats_at(m, 2), _DOWNLOAD: lambda m: _floats_at(m, 1), _STAMP: _in_range}


def _floats_at(m, i):
    try:
        float(m.group(i))
        return True
    except ValueError:
        return False


@contextlib.contextmanager
def _twin():
    old = (video._probe, video.known, _re.compile, _re.search, _re.match)
    oc, os_, om = old[2], old[3], old[4]

    def comp(p, flags=0):
        c = oc(p, flags)
        return _Guarded(c, _GUARD[p]) if p in _GUARD and not flags else c

    def search(p, s, flags=0):
        return comp(p, flags).search(s) if p in _GUARD and not flags else os_(p, s, flags)

    def match(p, s, flags=0):
        return comp(p, flags).match(s) if p in _GUARD and not flags else om(p, s, flags)
    video._probe, video.known = _fixed_probe, _fixed_known
    _re.compile, _re.search, _re.match = comp, search, match
    try:
        yield
    finally:
        video._probe, video.known, _re.compile, _re.search, _re.match = old


def _fid(req):
    fns = {s.get("fn") for s in req.get("steps", ())}
    for fn, fid in (("probe", "video-probe"), ("process", "video-nrprog"), ("known", "video-known"),
                    ("download", "video-download"), ("feed_frames_since", "video-stamp")):
        if fn in fns:
            return fid
    return "video-other"


def py_fixed(req):
    if req.get("op") != "steps":
        return None
    with _twin():
        ans = py_answer(req)
    return {"id": _fid(req), "ans": ans}


def FIXED(base):
    """Proofs: core/'s step answer is the bug, the port's is the stated fix
    (everything else in the answer - events, logs, files - unchanged)."""
    out = []

    def proof(fid, n, steps, runs, bug, fixed):
        req = {"op": "steps", "dir": str(base / "fix" / f"{fid}-{n}"), "files": [], "attrs": [],
               "prefs": "{side}\\settings.json", "steps": steps, "runs": runs}
        py = py_answer(req)
        assert py["a"]["steps"] == bug, (fid, py["a"]["steps"])
        rs = json.loads(json.dumps(py))
        rs["a"]["steps"] = fixed
        out.append({"id": fid, "req": req, "py": py, "rs": rs})
    pr = [{"fn": "probe", "folder": "{side}\\player", "src": "C:\\v\\a.mkv"}]
    na = "invalid literal for int() with base 10: 'N/A'"
    proof("video-probe", 1, pr, [{"stdout": "width=1280\nheight=720\nr_frame_rate=25/1\nnb_frames=N/A\nduration=4.0\n"}],
          [{"err": "ValueError", "msg": na}], [{"ok": ["1280", "720", 25.0, "100"]}])
    proof("video-probe", 2, pr, [{"stdout": "width=640\nheight=N/A\n"}],
          [{"err": "ValueError", "msg": na}],
          [{"err": "RuntimeError", "msg": "ffprobe could not read the video"}])
    proof("video-probe", 3, pr, [{"stdout": "width=640\nheight=480\nr_frame_rate=0/0\nduration=2\n"}],
          [{"err": "ZeroDivisionError", "msg": "float division by zero"}],
          [{"ok": ["640", "480", 30.0, "60"]}])
    return out
