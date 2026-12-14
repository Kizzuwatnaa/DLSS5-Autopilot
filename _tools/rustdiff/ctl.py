r"""core/ui/ctl_library.py, ctl_dlss.py, ctl_video.py, ctl_watch.py against
rust/crates/ctl (probe-ctl).

The real Python controllers run inside a recording fake window: the four
mixins composed the way app.App composes them, with shell, root, the queue,
threads and timers replaced by recorders. A script is a list of steps
(call a handler, run the started workers, pump the queue, fire the timers,
pick a banner/toast/menu action, take a snapshot of the controller's
state); the answer is the whole sequence of view writes, dialogs asked,
core calls made and snapshots.

Core calls go to RECORDED STUBS on both sides: every call is recorded with
its arguments and answered from the script's `answers` (a list per call,
taken front first, the last one sticky; {"raise": cls, "msg": m} raises).
The pure helpers the controllers lean on run for real on both sides
(installer.cause_of / record_lost, verdicts.route_failed / why_next,
community.route_name / for_game / game_class, diagnose.drop_never_ran,
dlssupdate.outdated, video.looks_like_url), and so does Game.installed and
os.stat on the game folders (fixtures, and this machine's game folders read
only). Nothing is installed, launched, fetched or written outside the
scratch folder.
"""
from __future__ import annotations

import copy
import itertools
import json
import os
import sys
import types
from pathlib import Path

from core import community, diagnose, dlssupdate as du, games, installer, sources, verdicts  # noqa: F401
from core import mirror, ownfg
from core.ui import ctl_dlss as CD
from core.ui import ctl_library as CL
from core.ui import ctl_media as CM
from core.ui import ctl_video as CV
from core.ui import ctl_watch as CW

from . import touch

# ---------------------------------------------------------------- the recorder


class Run:
    def __init__(self, req):
        self.req = req
        self.ev: list = []
        self.answers = copy.deepcopy(req.get("answers") or {})
        self.prefs = copy.deepcopy(req.get("prefs") or {})
        self.clock = float(req.get("clock", 1000000.0))
        self.mono = float(req.get("mono", 500.0))
        self.jobs: list = []
        self.timers: list = []
        self.q: list = []
        self.games = [mk_game(d) for d in req.get("games") or []]
        self.picks = {}

    def rec(self, *a):
        self.ev.append([fmt(x) for x in a])

    def answer(self, key):
        q = self.answers.get(key)
        if not isinstance(q, list) or not q:
            self.rec("no_answer", key)
            return None
        a = q.pop(0) if len(q) > 1 else q[0]
        if isinstance(a, dict) and "raise" in a:
            raise exc(a["raise"], a.get("msg", ""))
        return copy.deepcopy(a)

    def ref(self, a):
        """{"g": i} is the script's game i (the same object every time);
        {"new": {...}} a fresh one; null None."""
        if a is None:
            return None
        if isinstance(a, dict) and "g" in a:
            return self.games[a["g"]]
        if isinstance(a, dict) and "new" in a:
            return mk_game(a["new"])
        raise TypeError("bad game ref")

    def refs(self, a):
        return [self.ref(x) for x in a or []]


R: Run | None = None


class Stopped(Exception):
    pass


def exc(cls, msg):
    known = {"RateLimited": sources.RateLimited, "Unavailable": sources.Unavailable,
             "InstallError": installer.InstallError, "OwnFgError": ownfg.OwnFgError,
             "MirrorError": mirror.MirrorError}
    import builtins
    return (known.get(cls) or getattr(builtins, cls))(msg)


def mk_game(d):
    g = games.Game(name=d["name"], folder=Path(d["folder"]))
    if d.get("exe"):
        g.exe = Path(d["exe"])
    for k in ("bitness", "api", "api_why", "source", "kind", "exe_warning", "error"):
        if k in d:
            setattr(g, k, d[k])
    if d.get("install_root"):
        g.install_root = Path(d["install_root"])
    return g


def fmt(x):
    if isinstance(x, games.Game):
        return f"G:{x.name}"
    if isinstance(x, Path):
        return str(x)
    if x is None or isinstance(x, (bool, int, float, str)):
        return x
    if isinstance(x, (list, tuple)):
        return [fmt(v) for v in x]
    if isinstance(x, (set, frozenset)):
        return sorted(fmt(v) for v in x)
    if isinstance(x, dict):
        return {"__d": [[fmt(k), fmt(v)] for k, v in x.items()]}
    if isinstance(x, du.Entry):
        return {"__d": [["rel", x.rel], ["family", x.family], ["version", x.version], ["state", x.state],
                        ["original", x.original], ["label", x.label], ["backup", x.backup is not None],
                        ["path", str(x.path)]]}
    if isinstance(x, du.Report):
        return {"__d": [["done", fmt(x.done)], ["skipped", fmt(x.skipped)], ["notes", fmt(x.notes)],
                        ["error", x.error], ["refused", x.refused]]}
    if isinstance(x, diagnose.Report):
        return {"__d": [["ran", x.ran], ["verdict", fmt(x.verdict)], ["route", fmt(x.route)],
                        ["findings", [[f.level, f.title, f.detail] for f in x.findings]],
                        ["never_ran", x.never_ran]]}
    if isinstance(x, types.SimpleNamespace):
        return fmt(dict(vars(x)))
    if callable(x):
        return "fn"
    return type(x).__name__


# ---------------------------------------------------------------- core stubs

def call(name, args, kind=None):
    R.rec("core", name, *args)
    a = R.answer(name)
    return conv(kind, a) if kind else a


def conv(kind, a):
    if kind == "game":
        return R.ref(a)
    if kind == "games":
        return R.refs(a)
    if kind == "ns":
        return None if a is None else types.SimpleNamespace(**a)
    if kind == "dreport":
        if a is None:
            return None
        r = diagnose.Report(ran=bool(a.get("ran")), verdict=a.get("verdict", ""), route=a.get("route", ""),
                            never_ran=bool(a.get("never_ran")))
        for lv, t, d in a.get("findings") or []:
            r.add(lv, t, d)
        return r
    if kind == "ureport":
        return du.Report(done=list(a.get("done") or []), skipped=list(a.get("skipped") or []),
                         notes=list(a.get("notes") or []), error=a.get("error", ""), refused=a.get("refused", ""))
    if kind == "tuple":
        return tuple(a)
    return a


class Mod:
    """A module stand-in: names in `fns` are recorded stubs, the rest are the
    real module's (constants, classes, the pure helpers)."""

    def __init__(self, real, fns):
        self._real, self._fns = real, fns

    def __getattr__(self, name):
        f = self._fns.get(name)
        if f is not None:
            return f
        return getattr(self._real, name)


def G(g):
    return g


def mk_games_mod():
    def scan_all(progress=None):
        a = call("games.scan_all", [])
        for m in (a or {}).get("progress") or []:
            progress(m)
        return R.refs((a or {}).get("gs"))

    def quick_scan(known, progress=None):
        a = call("games.quick_scan", [list(known)])
        for m in (a or {}).get("progress") or []:
            progress(m)
        return R.refs(a.get("gs")), R.refs(a.get("fresh"))

    def enrich(g):
        a = call("games.enrich", [g])
        for k, v in ((a or {}).get("set") or {}).items():
            setattr(g, k, Path(v) if k in ("exe", "install_root") and v else v)
        return g

    def same_exe_once(gs):
        a = call("games.same_exe_once", [list(gs)])
        return list(gs) if a is None else [gs[i] for i in a]

    return Mod(games, {
        "scan_all": scan_all, "quick_scan": quick_scan, "enrich": enrich, "same_exe_once": same_exe_once,
        "manual": lambda p: call("games.manual", [str(p)], "game"),
    })


def mk_prefs():
    def get(key, default=None):
        return copy.deepcopy(R.prefs.get(key, default))

    def set_(key, value):
        R.rec("core", "prefs.set_", key, value)
        a = R.answer("prefs.set_") if "prefs.set_" in R.answers else None
        R.prefs[key] = copy.deepcopy(value)
        return a
    return types.SimpleNamespace(get=get, set_=set_)


class FileStub:
    def is_file(self):
        return bool(call("library.FILE.is_file", []))


def mk_detect():
    return lambda d, f, api, bits, sm, driver=None, shared=None, exe=None: call(
        "dlss.detect", [str(d), str(f), api, bits, sm, driver, str(exe)], "ns")


def mods():
    prefs = mk_prefs()
    gm = mk_games_mod()
    installer_m = Mod(installer, {
        "check_supported": lambda g: call("installer.check_supported", [g], "tuple"),
        "reliability": lambda g, r: call("installer.reliability", [g, r], "tuple"),
        "options_from_manifest": lambda d: call("installer.options_from_manifest", [str(d)]),
        "install": lambda g, opt, on_log=None: call("installer.install", [g, opt], "ns"),
        "last_failure": lambda d: call("installer.last_failure", [str(d)]),
    })
    gpu_m = types.SimpleNamespace(detect=lambda: call("gpu.detect", [], "tuple"),
                                  driver_version=lambda: call("gpu.driver_version", []))
    community_m = Mod(community, {"cached": lambda: call("community.cached", []),
                                  "fetch": lambda: call("community.fetch", [])})
    diagnose_m = Mod(diagnose, {
        "_manifest": lambda d: call("diagnose._manifest", [str(d)]),
        "analyse": lambda d, lf: call("diagnose.analyse", [str(d), lf], "dreport"),
        "windows_crash": lambda d, exe: (lambda a: (conv("ns", a[0]), a[1]))(
            call("diagnose.windows_crash", [str(d), exe])),
    })
    dlss_m = Mod(__import__("core.dlss", fromlist=["x"]), {"detect": mk_detect()})
    anticheat_m = types.SimpleNamespace(detect=lambda d, f: call("anticheat.detect", [str(d), str(f)], "ns"))
    library_m = types.SimpleNamespace(
        save=lambda gs, rows, ver, sm: call("library.save", [list(gs), [[list(k), v] for k, v in rows.items()], sm]),
        load=lambda ver, sm: (lambda a: None if a is None else (
            R.refs(a["games"]), {tuple(k): (False if v is False else tuple(v)) for k, v in a["rows"]},
            R.refs(a["changed"])))(call("library.load", [sm])),
        FILE=FileStub())
    video_fns = {
        "known": lambda: call("video.known", [], "game"),
        "default_dir": lambda: Path(call("video.default_dir", [])),
        "launch": lambda d, f=None: call("video.launch", [str(d), f]),
        "clipboard_url": lambda root: call("video.clipboard_url", []),
        "play_url": lambda d, u: call("video.play_url", [str(d), u]),
        "has_ffmpeg": lambda d: call("video.has_ffmpeg", [str(d)]),
        "toggle_nr": lambda: call("video.toggle_nr", []),
        "list_cameras": lambda d: call("video.list_cameras", [str(d)]),
        "list_screens": lambda: call("video.list_screens", []),
        "start_webcam": lambda d, t: call("video.start_webcam", [str(d), t]),
        "start_screen": lambda d, t: call("video.start_screen", [str(d), t]),
        "feed_frames_since": lambda d, t0: tuple(call("video.feed_frames_since", [str(d), t0])),
        "capture_frames_sent": lambda: call("video.capture_frames_sent", []),
        "stop_webcam": lambda: call("video.stop_webcam", []),
    }

    def progd(name, args, on_prog, on_log, ret="ret"):
        a = call(name, args)
        for p, m in (a or {}).get("prog") or []:
            on_prog(p, m)
        for t in (a or {}).get("log") or []:
            on_log(t)
        return (a or {}).get(ret)
    video_fns["prepare"] = lambda folder, on_prog=None, on_log=None: R.ref(
        progd("video.prepare", [str(folder)], on_prog, on_log, "g"))
    video_fns["ensure_ffmpeg"] = lambda folder, on_prog=None, on_log=None: progd(
        "video.ensure_ffmpeg", [str(folder)], on_prog, on_log)
    video_fns["download"] = lambda folder, u, full_quality=False, on_prog=None, on_log=None: progd(
        "video.download", [str(folder), u, full_quality], on_prog, on_log)
    video_fns["process"] = lambda folder, f, scale="native", style=0, on_prog=None, on_log=None: progd(
        "video.process", [str(folder), str(f), scale, style], on_prog, on_log)
    video_m = Mod(__import__("core.video", fromlist=["x"]), video_fns)

    # DLSS 5 on any window: core/mirror.py and the one installer call it makes
    class FakeProc:
        def __init__(self, pid):
            self.pid = pid

        def poll(self):
            return None if call("mirror.alive", [self.pid]) else 0

        def terminate(self):
            call("mirror.stop", [self.pid])

    def _bad_folder():
        raise TypeError("bad folder")

    def m_install(g, opt, on_step=None, on_prog=None, on_log=None):
        a = call("mirror.install", [g])
        for p_, m_ in (a or {}).get("prog") or []:
            on_step(p_, 100, m_)
        for t_ in (a or {}).get("log") or []:
            on_log(t_)
    mirror_m = Mod(mirror, {
        "default_dir": lambda: (lambda a: Path(a) if isinstance(a, str) else _bad_folder())(
            call("mirror.default_dir", [])),
        "running_game": lambda: (lambda a: a if isinstance(a, str) else "")(call("mirror.running_game", [])),
        "ready": lambda d: call("mirror.ready", [str(d)]),
        "targets": lambda: (lambda a: [x if isinstance(x, str) else "" for x in a] if isinstance(a, list) else [])(
            call("mirror.targets", [])),
        "prepare": lambda d, on_log=None: R.ref(progd("mirror.prepare", [str(d)], None, on_log, "g")),
        "start": lambda d, target: FakeProc(call("mirror.start", [str(d), target])["pid"]),
    })
    cv_installer_m = Mod(installer, {"install": m_install})

    def du_update(g, families=None, allow_anticheat=False, progress=None):
        a = call("du.update", [g, families, allow_anticheat])
        for d, t in (a or {}).get("prog") or []:
            progress(d, t)
        return conv("ureport", (a or {}).get("rep") or {})

    def du_scan(g, fresh=False):
        a = call("du.scan", [g, fresh])
        out = []
        for d in a or []:
            out.append(du.Entry(path=g.folder / d["rel"], rel=d["rel"], family=d["family"], version=d["version"],
                                state=d["state"], original=d.get("original", ""), label=d.get("label", ""),
                                backup=Path("b") if d.get("backup") else None))
        return out
    du_m = Mod(du, {
        "load_cache": lambda: call("du.load_cache", []),
        "save_cache": lambda data: call("du.save_cache", [data]),
        "scan": du_scan,
        "anticheat_info": lambda g: call("du.anticheat_info", [g], "tuple"),
        "running": lambda g, procs=None: call("du.running", [g, procs]),
        "held": lambda g: call("du.held", [g]),
        "set_held": lambda g, on: call("du.set_held", [g, on]),
        "newest": lambda refresh=False: call("du.newest", [refresh]),
        "update": du_update,
        "restore": lambda g: conv("ureport", call("du.restore", [g]) or {}),
    })
    art_m = types.SimpleNamespace(
        listen=lambda fn: None,
        find=lambda g: call("art.find", [g], "ns"),
        peek=lambda g: call("art.peek", [g], "ns"),
        choose=lambda g, kind, p: call("art.choose", [g, kind, p]),
        reset=lambda g: call("art.reset", [g]),
        retry=lambda: call("art.retry", []),
        forget=lambda: call("art.forget", []))
    imaging_m = types.SimpleNamespace(
        picture=lambda p, w, h, bg=None: call("imaging.picture", [str(p), w, h]),
        exe_icon=lambda exe, size, bg: call("imaging.exe_icon", [str(exe), size]),
        brightness=lambda buf, k: f"{buf}*{k!r}",
        photo=lambda tk, b, w, h, root=None: f"img({b},{w}x{h})")
    log_m = types.SimpleNamespace(
        exception=lambda msg, e=None: R.rec("core", "log.exception", msg),
        write=lambda text, level="": R.rec("core", "log.write", text))
    clock = types.SimpleNamespace(time=lambda: R.clock, monotonic=lambda: R.mono)

    class FakeThread:
        def __init__(self, target=None, daemon=None):
            self.target = target

        def start(self):
            R.rec("spawn")
            R.jobs.append(self.target)
    import threading
    thr = types.SimpleNamespace(Thread=FakeThread, Lock=threading.Lock)

    def format_exc():
        e = sys.exc_info()[1]
        return f"Traceback (most recent call last):\n  File \"x\"\n{type(e).__name__}: {e}\n"
    tb = types.SimpleNamespace(format_exc=format_exc)
    watch_m = types.SimpleNamespace(procs=lambda: call("watch.procs", []))
    autopilot_m = types.SimpleNamespace(plan=lambda rec, opts, shared, g, klass="", driver="": call(
        "autopilot.plan", [rec, opts, g, klass, driver]),
                                        probe_verdict=lambda g: call("autopilot.probe_verdict", [g]))
    theme = types.SimpleNamespace(**{k: getattr(CL.T, k) for k in dir(CL.T) if k.isupper()})
    theme.px = lambda n: n
    return {
        CL: dict(anticheat=anticheat_m, community=community_m, components=types.SimpleNamespace(
            stale_counts=lambda roots: call("components.stale_counts", [list(roots)])),
            diagnose=diagnose_m, dlss=dlss_m, games=gm, gpu=gpu_m, installer=installer_m, library=library_m,
            log=log_m, prefs=prefs, video=video_m, art=art_m, imaging=imaging_m, threading=thr, time=clock,
            traceback=tb, T=theme),
        CD: dict(du=du_m, log=log_m, watch=watch_m, threading=thr, time=clock),
        CV: dict(log=log_m, video=video_m, threading=thr, time=clock, traceback=tb, mirror=mirror_m,
                 installer=cv_installer_m),
        CW: dict(autopilot=autopilot_m, community=community_m,
                 clip=types.SimpleNamespace(poll=lambda target, on_log=None: progd(
                     "clip.poll", [str(target)], None, on_log)), diagnose=diagnose_m, dlss=dlss_m, gpu=gpu_m,
                 installer=installer_m, log=log_m, prefs=prefs, threading=thr, time=clock, T=theme,
                 Lookout=FakeLookout, Tray=FakeTray,
                 crash_is_this_session=lambda c, d: call("ctl_game.crash_is_this_session", [str(d)]),
                 fault_while_closing=lambda d, c: call("ctl_game.fault_while_closing", [str(d)]),
                 fault_in_this_folder=lambda c, d: call("ctl_game.fault_in_this_folder", [str(d)]),
                 note_closing_fault=lambda rep, c: call("ctl_game.note_closing_fault", []),
                 waiting_verdict=lambda rep: call("ctl_game.waiting_verdict", []),
                 crashed_waiting=lambda mod: call("ctl_game.crashed_waiting", [mod])),
    }


class FakeLookout:
    def __init__(self, cb):
        self.cb = cb

    def set_games(self, gs):
        return call("lookout.set_games", [list(gs or [])])

    def start(self):
        call("lookout.start", [])

    def stop(self):
        call("lookout.stop", [])

    def count(self):
        return call("lookout.count", [])


class FakeTray:
    def __init__(self, title, ico, cb):
        R.rec("view", "tray_new", title)

    def show(self):
        R.rec("view", "tray_show")
        return R.answer("tray.show")

    def notify(self, title, text, warn=False):
        R.rec("view", "tray_notify", title, text, warn)

    def hide(self):
        R.rec("view", "tray_hide")


# ---------------------------------------------------------------- the fake window

class Page:
    def __init__(self, name):
        self.name = name

    def progress(self):
        R.rec("view", "page_progress", self.name)

    def job_progress(self):
        R.rec("view", "page_job_progress", self.name)

    def paint_progress(self):
        R.rec("view", "page_paint_progress", self.name)
        return R.answer("page.paint_progress")


class Kit:
    def __init__(self):
        self.menu = None

    def top(self):
        return self.menu

    def pop(self):
        R.rec("view", "menu_pop")
        self.menu = None


class Shell:
    def __init__(self):
        self.pages = {"dlss": Page("dlss"), "video": Page("video"), "library": Page("library"),
                      "game": Page("game")}
        self.page = None
        self.kit = Kit()
        self._watching = None

    @property
    def watching(self):
        return self._watching

    @watching.setter
    def watching(self, v):
        R.rec("view", "watching", v[0], v[1])
        self._watching = v

    def status(self, t):
        R.rec("view", "status", t)

    def busy(self, t):
        R.rec("view", "busy", t)

    def error(self, title, text):
        R.rec("view", "error", title, text)

    def info(self, title, text):
        R.rec("view", "info", title, text)

    def ask(self, title, text, yes, no, danger=False):
        R.rec("view", "ask", title, text, yes, no, danger)
        return bool(R.answer("ask"))

    def show(self, name, remember=True):
        R.rec("view", "show", name)
        self.page = self.pages.get(name)

    def banner(self, key, text, actions):
        R.rec("view", "banner", key, text, [[a[0], a[2]] for a in actions])
        R.picks["banner"] = [a[1] for a in actions]

    def unbanner(self, key):
        R.rec("view", "unbanner", key)

    def toast(self, title, text, actions, accent, glyph, timeout):
        R.rec("view", "toast", title, text, [[a[0], a[2]] for a in actions], accent, glyph, timeout)
        R.picks["toast"] = [a[1] for a in actions]

    def draw_rail(self):
        R.rec("view", "draw_rail")

    def rail_menu(self, items, anchor, width, max_rows=8):
        R.rec("view", "rail_menu", [None if i is None else [i[0], i[2] if len(i) > 2 else True] for i in items],
              anchor, width, max_rows)
        R.picks["menu"] = [None if i is None else i[1] for i in items]
        self.kit.menu = object()
        return self.kit.menu

    def remember_window(self):
        R.rec("view", "remember_window")
        a = R.answer("shell.remember_window") if "shell.remember_window" in R.answers else None
        return a


class Root:
    def after(self, ms, fn):
        R.rec("view", "after", ms)
        a = R.answer("root.after") if "root.after" in R.answers else None
        R.timers.append(fn)
        return f"after#{len(R.timers)}"

    def withdraw(self):
        R.rec("view", "withdraw")

    def deiconify(self):
        R.rec("view", "deiconify")

    def lift(self):
        R.rec("view", "lift")

    def focus_force(self):
        R.rec("view", "focus_force")

    def destroy(self):
        R.rec("view", "destroy")


class GamePage:
    def __init__(self, keys):
        self.backdrops = {k: 1 for k in keys}


class Queue:
    def put(self, item):
        R.rec("q", item[0])
        R.q.append(item)


def make_app(req):
    class App(CL.LibraryControl, CW.WatchControl, CD.DlssControl, CV.VideoControl):
        pass
    a = App.__new__(App)
    a.root = Root()
    a.q = Queue()
    a.busy = False
    a.game = None
    a.action = ""
    a._community = None
    a.support = None
    a.capturing = ""
    a._library_init()
    a._video_init()
    a._watch_init()
    a._dlss_init()
    a.shell = Shell()
    a.game_page = GamePage(req.get("backdrops") or [])
    a.write = lambda text, tag="": R.rec("view", "write", text, tag)
    a.refresh = lambda page, soft=False: R.rec("view", "refresh", page, soft)

    def open_game(g):
        R.rec("view", "open_game", g)
        a.game = g
    a.open_game = open_game
    a.offer_crash_report = lambda: R.rec("view", "offer_crash_report")
    a.forget_diagnosis = lambda: R.rec("view", "forget_diagnosis")
    a.autopilot = lambda routes=None, ask=True: R.rec("view", "autopilot", routes, ask)
    a.diagnose = lambda: R.rec("view", "diagnose")
    a._measure_session = lambda folder, route, n: call("ctl_game.measure_session", [str(folder), route, n])
    a._on_log = lambda payload: a.write(*(payload if isinstance(payload, tuple) else (payload, "")))
    return a


def set_game_result_watch(a):
    """What _on_lookdiag leaves on the game page, read back in the snapshot."""
    out = {}
    for k in ("_last_diag", "_last_crash", "_card_measured", "result"):
        if hasattr(a, k):
            out[k] = getattr(a, k)
    return out


# ---------------------------------------------------------------- snapshots

def safe(fn):
    try:
        return fmt(fn())
    except Exception as e:
        return {"raised": type(e).__name__}


def snap(a, which):
    s = {}
    if "library" in which:
        s["lib"] = {
            "scan_note": a.scan_note, "scan_failed": a.scan_failed, "scanning": a.scanning, "busy": a.busy,
            "query": a.query, "filter": a.filter, "arch": a.arch, "sort": a.sort, "sort_desc": a.sort_desc,
            "show_hidden": a.show_hidden, "stale": fmt(a.stale), "verdicts": fmt(a.verdicts),
            "recheck": sorted(a._recheck), "recheck_id": a._recheck_id, "rows": fmt(a._rows),
            "games": [[str(g.name), str(g.folder)] for g in a.all_games],
            "hidden": safe(a.hidden), "have": safe(a.have_library),
            "covers": fmt(a.covers), "cover_busy": sorted(a._cover_busy), "shared": fmt(a.shared),
            "community": fmt(a._community), "lib_job": a._lib_job is not None, "sm": fmt(a.sm),
            "asked_art": bool(getattr(a, "_asked_online_art", False)),
            "backdrops": sorted(a.game_page.backdrops),
        }
        with a.card_pass():
            s["lib"]["cards"] = [[str(g.name), safe(lambda g=g: a.card(g))] for g in a.all_games if g.exe]
            s["lib"]["visible"] = safe(a.visible)
            s["lib"]["counts"] = safe(a.counts)
        s["lib"]["targets"] = safe(a.update_targets)
        s["lib"]["shared_lines"] = [safe(lambda g=g: a.shared_line(g)) for g in a.all_games]
    if "dlss" in which:
        s["dlss"] = {
            "data": fmt(a.dlss_data), "scanning": a.dlss_scanning, "seen": fmt(a.dlss_seen), "job": a.dlss_job,
            "pct": a.dlss_pct, "queue": fmt(a.dlss_queue), "results": fmt(a.dlss_results),
            "pending": a.dlss_pending, "batch": fmt(a.dlss_batch), "reread_q": fmt(a.dlss_reread_q),
            "rereading": a._dlss_rereading, "late": fmt(a._dlss_late), "waiting": a._dlss_waiting,
            "wait_fresh": a._dlss_wait_fresh, "busy": a.busy, "action": a.action,
        }
        s["dlss"]["rows"] = safe(lambda: [[r["g"], [e.family for e in r["behind"]], r["anticheat"], r["held"],
                                            r["running"], r["restorable"], len(r["entries"])]
                                           for r in a.dlss_rows()])
        s["dlss"]["todo"] = safe(lambda: [r["g"] for r in a.dlss_todo()])
        s["dlss"]["lines"] = [[str(g.name), safe(lambda g=g: a.dlss_line(g))] for g in a.all_games]
        s["dlss"]["due"] = safe(a.dlss_due)
    if "video" in which:
        s["video"] = {k: fmt(getattr(a, k)) for k in ("video_busy", "video_progress", "cameras", "screens",
                                                      "camera", "screen", "video_url", "capturing")}
        s["video"]["vprog_job"] = a._vprog_job is not None
        s["video"]["games"] = [str(g.name) for g in a.all_games]
        s["video"]["mirror"] = {
            "busy": a.mirror_busy, "progress": fmt(a.mirror_progress), "seen": fmt(a.mirror_seen),
            "targets": fmt(a.mirror_targets), "target": a.mirror_target,
            "pid": a.mirror_proc.pid if a.mirror_proc is not None else None, "on": a.mirror_on,
            "error": a.mirror_error, "mprog_job": a._mprog_job is not None, "mlook_job": a._mlook_job is not None,
            "state": a.mirror_state(), "job": [bool(a.busy), a.action]}
    if "watch" in which:
        s["watch"] = {"running": sorted(a.running), "since": fmt(dict(sorted(a.running_since.items()))),
                      "plans": fmt(a.plans), "verdicts": fmt(a.verdicts), "to_tray": a.hidden_to_tray,
                      "tray": a.tray is not None, "pending": fmt(getattr(a, "_pending_open", None)),
                      "try_token": a._try_token is not None, "game_side": fmt(set_game_result_watch(a)),
                      "is_running": [a.is_running(g) for g in a.all_games]}
    return s


# ---------------------------------------------------------------- the runner

SETTABLE = {"busy", "action", "support", "scanning", "show_hidden", "dlss_scanning", "dlss_job", "hidden_to_tray",
            "video_busy", "capturing", "camera", "screen", "video_full", "video_scale", "video_style",
            "mirror_target",
            "dlss_pending", "dlss_data", "query", "filter", "stale", "verdicts", "shared", "plans", "_community"}


def arg(a):
    if isinstance(a, dict) and ("g" in a or "new" in a):
        return R.ref(a)
    if isinstance(a, list):
        return [arg(x) for x in a]
    return a


def run_jobs():
    while R.jobs:
        j = R.jobs.pop(0)
        try:
            j()
        except Exception as e:
            R.rec("job_raised", type(e).__name__)


def pump(a):
    while R.q:
        kind, payload = R.q.pop(0)
        h = getattr(a, f"_on_{kind}", None)
        if h is None:
            R.rec("no_handler", kind)
            continue
        try:
            h(payload)
        except Exception as e:
            R.rec("handler_raised", kind, type(e).__name__)


def step(a, st):
    op = st[0]
    if op == "call":
        name, args = st[1], st[2:]
        kw = {}
        if args and isinstance(args[-1], dict) and "kw" in args[-1]:
            kw = {k: arg(v) for k, v in args[-1]["kw"].items()}
            args = args[:-1]
        try:
            ret = getattr(a, name)(*[arg(x) for x in args], **kw)
            if ret is not None:
                R.rec("ret", ret)
        except Exception as e:
            R.rec("raise", type(e).__name__)
    elif op == "jobs":
        run_jobs()
    elif op == "pump":
        pump(a)
    elif op == "settle":
        for _ in range(50):
            if not R.jobs and not R.q:
                break
            run_jobs()
            pump(a)
    elif op == "timers":
        ts, R.timers = R.timers, []
        for fn in ts:
            try:
                fn()
            except Exception as e:
                R.rec("timer_raised", type(e).__name__)
    elif op == "set":
        k, v = st[1], st[2]
        assert k in SETTABLE or k == "game", k
        setattr(a, k, R.ref(v) if k == "game" else copy.deepcopy(v))
    elif op == "clock":
        R.clock, R.mono = float(st[1]), float(st[2])
    elif op == "page":
        a.shell.page = a.shell.pages.get(st[1])
    elif op == "pick":
        acts = R.picks.get(st[1]) or []
        fn = acts[st[2]] if st[2] < len(acts) else None
        R.rec("picked", st[1], st[2])
        if fn is not None:
            try:
                fn()
            except Exception as e:
                R.rec("raise", type(e).__name__)
    elif op == "look":
        a.lookout.cb((st[1], st[2], None))
    elif op == "tray":
        a.q.put(("tray", st[1]))
    elif op == "art":
        a.q.put(("art", st[1]))
    elif op == "games":
        a.all_games = R.refs(st[1])
    elif op == "snap":
        R.ev.append(["snap", snap(a, st[1])])
    else:
        raise ValueError(op)


def py_answer(req):
    if req.get("op") == "media":
        return {"ok": json.loads(json.dumps(getattr(CM, req["fn"])(*req["args"])))}
    if req.get("op") == "libfn":
        return {"ok": getattr(CL, req["fn"])(*req["args"])}
    global R
    R = Run(req)
    saved = []
    table = mods()
    import tkinter.filedialog as fd
    from core.ui import tray as tray_mod
    import webbrowser
    import core
    patches = [(fd, "askopenfilename", lambda title="", parent=None, filetypes=(): (
                  R.rec("view", "askopenfilename", title, [list(t) for t in filetypes]), R.answer("dialog"))[1]),
               (fd, "askdirectory", lambda title="", parent=None: (
                  R.rec("view", "askdirectory", title), R.answer("dialog"))[1]),
               (webbrowser, "open", lambda p: R.rec("view", "open_folder", p)),
               (core, "covers", types.SimpleNamespace(undecided=lambda: call("covers.undecided", []))),
               # on_close imports it itself: a real tray icon must never come up
               (tray_mod, "Tray", FakeTray)]
    for mod, names in table.items():
        for k, v in names.items():
            patches.append((mod, k, v))
    for mod, k, v in patches:
        saved.append((mod, k, getattr(mod, k, None)))
        setattr(mod, k, v)
    try:
        a = make_app(req)
        if req.get("page"):
            a.shell.page = a.shell.pages.get(req["page"])
        a.all_games = R.refs(req.get("all"))
        if req.get("game") is not None:
            a.game = R.ref({"g": req["game"]})
        for st in req.get("steps") or []:
            step(a, st)
        return {"ok": R.ev}
    finally:
        for mod, k, v in reversed(saved):
            setattr(mod, k, v)
        R = None


# ---------------------------------------------------------------- the questions

def requests(base: Path, games_: list[Path]):
    yield from media_questions()
    yield from libfn_questions()
    yield from scripts(base, games_)


# ---------------------------------------------------------------- ctl_media

def _m(fn, *args):
    return {"op": "media", "fn": fn, "args": list(args)}


U = chr     # non-ASCII test data as code points (no such letters in source)
BS = chr(92)
MEDIA_NAMES = [
    "Cyberpunk2077-20261212T202304Z.png", "Cyberpunk2077-20261212T202304Z-2.png",
    "Cyberpunk2077-20261212T202304Z-9.png", "Cyberpunk2077-20261212T202304Z-1.png",
    "Cyberpunk2077-20261212T202304Z-10.png", "cyberpunk2077-20261212t202304z.PNG",
    "Cyberpunk2077-benchmark-20261213T010203Z.png", "x-BENCHMARK-20261213T010203Z-3.png",
    "-benchmark-20261213T010203Z.png", " -benchmark-20261213T010203Z.png",
    "Cyberpunk_2077-20261212-202304Z.mp4", "Cyberpunk_2077-20261212-202304z.MP4",
    "Cyberpunk_2077-20261212T202304Z.mp4", "a-20261212-202304Z.png", "-20261212T202304Z.png",
    " -20261212T202304Z.png", "\t-20261212T202304Z.png", U(0x2003) + "-20261212T202304Z.png",
    "a-2026121-202304Z.mp4", "a-20261212-20230Z.mp4", "a-2026x212T202304Z.png",
    "a-" + "".join(U(0x661 + i) for i in range(8)) + "T202304Z.png",
    "a-20261212T202304K.png", "a20261212T202304Z.png", "a-20261212T202304Z.jpg",
    "a-20261212T202304Z.png.tmp", "png", ".png", "", "x",
    "S" + U(0xF6) + "ren " + U(0x2603) + "-20260101T000000Z.png",
    "G" + U(0x130) + "ZEM-20260101T000000Z.png", "game-benchmark-benchmark-20260101T000000Z.png",
    "a--20260101T000000Z-2.png", "a-20260101T000000Z--2.png", U(0x212A) + "elvin-20260101T000000Z.png",
    "be" + U(0x212A) + "-benchmar" + U(0x212A) + "-20260101T000000Z.png", "a\n-20260101T000000Z.png",
    "a-20260101T000000Z.png\n",
]


def media_questions():
    for n in MEDIA_NAMES:
        yield _m("parse", n)
        yield _m("safe_name", n)
    for n in ["Cyberpunk 2077", "  ..__x__..  ", "a" * 70 + "b", "._" * 40 + "z", U(0xE9) + "t" + U(0xE9),
              "", "...", "Half-Life 2: Episode One", "x" * 59 + " y" * 5, "Game" + U(0x130)]:
        yield _m("safe_name", n)
        yield _m("game_keys", n, n)
        yield _m("game_keys", n, "")
        yield _m("game_keys", "", n)
    for p, b in [("Jupiter", ""), ("", "Galileo"), (" jupiter\n", ""), ("JUPITER", "x"), ("Steam Deck", "Valve"),
                 ("", ""), ("Jupiter2", ""), (U(0xA0) + "Galileo" + U(0x3000), ""), ("x", " GALILEO "),
                 ("\x1cJupiter\x1f", ""), ("Jup" + U(0x130) + "ter", "")]:
        yield _m("is_deck", p, b)
    for n in [0, 1, 1023, 1024, 1025, 1024 * 1023, 1024 * 1024 - 1, 1024 * 1024, 1024 * 1024 + 52428,
              1024 * 1024 + 52429, 1024 * 1024 * 15 + 104857, 10 ** 12, 2 ** 62]:
        yield _m("size_text", n)
    lib = [["Cyberpunk 2077", "Cyberpunk2077", "Cyberpunk 2077"], ["Half-Life 2", "hl2", "Half-Life 2"],
           ["Twin", "Cyberpunk2077", "Other"], ["Clip Only", "", "Clip Only"], "bad", ["a", "b"],
           ["x", None, "y"], ["N" + U(0xE4) + "me", "N" + U(0xE4) + "me", ""], ["Unknown", "UNKNOWN", ""]]
    P, V = "C:/Users/u/Pictures/DLSS5-Autopilot/", "C:/Users/u/Videos/DLSS5-Autopilot/"
    files = [[P + n, n, i * 700001] for i, n in enumerate(MEDIA_NAMES)]
    files += [[V + "Cyberpunk_2077-20261213-000000Z.mp4", "Cyberpunk_2077-20261213-000000Z.mp4", 31457280],
              [V + "Clip_Only-20250101-101010Z.mp4", "Clip_Only-20250101-101010Z.mp4", 9],
              [P + "HL2-20240101T000000Z.png", "HL2-20240101T000000Z.png", 1],
              [P + "hl2-20240101T000000Z.png", "hl2-20240101T000000Z.png", 1],
              [P + "orphan-20240101T000000Z.png", "orphan-20240101T000000Z.png", 5],
              [P + "ORPHAN-20240102T000000Z.png", "ORPHAN-20240102T000000Z.png", 5],
              [P + "x", "x", 1], ["a", "b-20240101T000000Z.png", -1], ["a", "b-20240101T000000Z.png", 1.0],
              ["a", "b-20240101T000000Z.png", True], ["a", "b-20240101T000000Z.png", 2 ** 63],
              ["a", "b-20240101T000000Z.png", 2 ** 63 - 1],
              ["a", "b-20240101T000000Z.png"], [1, "b-20240101T000000Z.png", 1], "junk", None,
              [P + "n.png", "n" + U(0xE4) + "me-20240101T000000Z.png", 3],
              [P + "unknown.png", "unknown-20230101T000000Z.png", 3]]
    yield _m("group", files, lib)
    yield _m("group", files[::-1], lib[::-1])
    yield _m("group", files, [])
    yield _m("group", [], lib)
    yield _m("group", "nope", None)
    yield _m("group", files[:5], lib)
    q = '"x-dlss5-autopilot"'
    for t in ['{"apps": [{"name": "a", ' + q + ': "C:' + BS * 2 + 'G"}, {"name": "b"}, {' + q + ': "C:' + BS * 2
              + 'G"}, {' + q + ': ""}, {' + q + ': 5}, "str", {' + q + ': "B"}]}',
              '{"apps": {}}', '[]', '', 'nul', '{"apps": [], "apps": [{' + q + ': "dup"}]}',
              '{"apps": [{' + q + ': "a", ' + q + ': "b"}]}', '{"apps": [NaN, {' + q + ': "n"}]}',
              '[' * 3000 + ']' * 3000, '{"apps": [' * 1400 + ']}' * 1400,
              '{"apps": [{' + q + ': "' + BS + 'u00e9"}]}', U(0xFEFF) + '{"apps": []}']:
        yield _m("stream_listed", t)


# ---------------------------------------------------------------- ctl_library's pure helpers

CARD_STATUSES = ["installed", "needs a look", "beta", "experimental", "reading...", "unreadable",
                 "choose architecture / api", "unsupported", "working", "working  " + U(0xB7) + "  61.5 fps",
                 "working2", "update (3)", "update ()", "update (", "update (x) ", "reinstall - was DX11",
                 "reinstall - was ", "5 of 7 worked for others", "x of y of z worked for others",
                 " worked for others", "of worked for others", "EAC found", "", "Installed", U(0x130) + "nstalled"]


def libfn_questions():
    for st in CARD_STATUSES:
        yield {"op": "libfn", "fn": "card_words", "args": [st]}
    for f in ["C:" + BS + "Games" + BS + "Alpha", "c:/games/ALPHA/", U(0x130) + "STANBUL", U(0x3A3) + "A" + U(0x3A3),
              U(0x1E9E), U(0x212A) + "elvin", "", " A "]:
        yield {"op": "libfn", "fn": "name_key", "args": [f]}


# ---------------------------------------------------------------- the scripts

ALL4 = ["library", "dlss", "video", "watch"]
FAIL = "Not started since the install."
SNAP = ["snap", ALL4]
SETTLE = ["settle"]


def _fixtures(base: Path) -> list:
    rec = '{"path": "feeder", "files": ["dxgi.dll"]}'
    touch(base / "alpha" / "bin" / "alpha.exe")
    touch(base / "alpha" / "bin" / "dlss5-autopilot.json", rec)
    touch(base / "beta" / "beta.exe")
    touch(base / "gamma" / "gamma.exe")
    touch(base / "gamma" / "dlss5-autopilot.json", rec)
    (base / "delta").mkdir(parents=True, exist_ok=True)
    touch(base / "player" / "mpc-hc64.exe")
    touch(base / "player" / "dlss5-autopilot.json", rec)
    touch(base / "eps\u00f6" / "eps.exe")
    touch(base / "zeta" / "zeta.exe")
    touch(base / "added" / "added.exe")
    j = lambda *p: str(base.joinpath(*p))  # noqa: E731
    return [
        dict(name="Alpha", folder=j("alpha"), exe=j("alpha", "bin", "alpha.exe"), bitness=64, api="DX12",
             source="Steam"),
        dict(name="Beta", folder=j("beta"), exe=j("beta", "beta.exe"), bitness=64, api="DX11", source="Epic"),
        dict(name="Gamma", folder=j("gamma"), exe=j("gamma", "gamma.exe"), bitness=32, api="DX9"),
        dict(name="Delta", folder=j("delta"), bitness=64, api="DX11", source="GOG"),
        dict(name="DLSS5 Player", folder=j("player"), exe=j("player", "mpc-hc64.exe"), bitness=64, api="DX11",
             kind="video"),
        dict(name="Eps\u00f6 \u00c7", folder=j("eps\u00f6"), exe=j("eps\u00f6", "eps.exe"), bitness=64,
             api="DX12", source="Steam", exe_warning="protected"),
        dict(name="zeta", folder=j("zeta").replace("\\", "/"), exe=j("zeta", "zeta.exe"), bitness=None, api="DX11",
             source="Manual"),
        dict(name="Added", folder=j("added"), exe=j("added", "added.exe"), bitness=64, api="DX11",
             source="Manual"),
    ]


def _defaults(gd: list) -> dict:
    return {
        "gpu.detect": [["NVIDIA GeForce RTX 4060 Ti", 89]],
        "gpu.driver_version": ["621.40"],
        "community.cached": [{}],
        "community.fetch": [{"games": {"alpha.exe": {"routes": {"feeder": {"worked": 3, "failed": 1},
                                                                "optiscaler": {"worked": 3, "failed": 4}}},
                                       "beta.exe": {"routes": {"feeder": {"worked": 0, "failed": 2}}}}}],
        "installer.check_supported": [[True, ""]],
        "dlss.detect": [{"recommended": "feeder", "options": ["feeder", "optiscaler"], "native_dlss": False,
                         "upscaler": "fsr", "reason": ""}],
        "installer.reliability": [["beta", "why"]],
        "anticheat.detect": [{"present": False, "summary": ""}],
        "diagnose._manifest": [{"api": "DX12", "path": "feeder"}],
        "art.find": [{"accent": "#123456", "cover": "C:\\c.jpg"}],
        "art.peek": [None], "art.choose": [""], "art.reset": [None], "art.retry": [None], "art.forget": [None],
        "covers.undecided": [True],
        "imaging.picture": ["buf"], "imaging.exe_icon": ["icon"],
        "library.save": [None], "library.load": [None], "library.FILE.is_file": [False],
        "video.known": [None],
        "games.enrich": [{}],
        "games.quick_scan": [{"progress": ["quick"], "gs": [{"g": 0}, {"g": 1}], "fresh": [{"g": 1}]}],
        "games.scan_all": [{"progress": ["reading steam", "Reading EPIC"],
                            "gs": [{"g": 0}, {"g": 1}, {"g": 2}, {"g": 3}]}],
        "games.manual": [{"g": 7}], "games.same_exe_once": [None],
        "components.stale_counts": [{}],
        "installer.options_from_manifest": ["opt"], "installer.install": [{"warnings": []}],
        "ask": [True], "dialog": [""],
        "du.load_cache": [{}], "du.save_cache": [None],
        "du.scan": [[{"rel": "nvngx_dlss.dll", "family": "dlss", "version": "3.7.20", "state": "original"},
                     {"rel": "nvngx_dlssg.dll", "family": "dlssg", "version": "3.7.10", "state": "original",
                      "backup": True}]],
        "du.anticheat_info": [["", ""]], "du.running": [""], "du.held": [False], "du.set_held": [None],
        "du.newest": [{"dlss": {"label": "310.9.1", "version": "310.9.1"},
                       "dlssg": {"label": "310.9.1", "version": "310.9.1"}}],
        "du.update": [{"prog": [[1, 3], [2, 3], [3, 3]], "rep": {"done": ["nvngx_dlss.dll  3.7.20 -> 310.9.1"]}}],
        "du.restore": [{"done": ["nvngx_dlss.dll  back"]}],
        "watch.procs": [[]],
        "video.default_dir": ["C:/DLSS5 Player"],
        "video.prepare": [{"prog": [[10, "a"], [50, "b"]], "log": ["l1"], "g": {"g": 4}}],
        "video.launch": [None], "video.clipboard_url": [""], "video.play_url": [None], "video.has_ffmpeg": [True],
        "video.ensure_ffmpeg": [{"prog": [[1, "ff"]]}], "video.download": [{"ret": "C:\\v.mp4", "log": ["dl"]}],
        "video.process": [{"ret": "C:\\o.mp4", "prog": [[5, "r"]]}], "video.toggle_nr": [True],
        "video.list_cameras": [["cam1", "cam2"]], "video.list_screens": [["screen 1"]],
        "video.start_webcam": [None], "video.start_screen": [None], "video.feed_frames_since": [[5, True]],
        "video.capture_frames_sent": [10], "video.stop_webcam": [None],
        "mirror.default_dir": ["C:/Users/x/AppData/Local/dlss5-autopilot/mirror"], "mirror.running_game": [""],
        "mirror.ready": [False, False, True], "mirror.targets": [["screen 1", "window: Notepad"]],
        "mirror.prepare": [{"log": ["      dlss5-mirror.exe -> mirror"], "g": {"g": 7}}],
        "mirror.install": [{"prog": [[0, "ReShade"], [50, "the feeder"]], "log": ["      feed.cfg"]}],
        "mirror.start": [{"pid": 4242}], "mirror.alive": [True, False], "mirror.stop": [None],
        "page.paint_progress": [False], "tray.show": [True],
        "lookout.set_games": [2], "lookout.start": [None], "lookout.stop": [None], "lookout.count": [2],
        "installer.last_failure": [None],
        "diagnose.analyse": [{"ran": True, "verdict": FAIL, "route": "feeder",
                              "findings": [["bad", "If you DID start it", "x"],
                                           ["warn", "w", "play once and check again"], ["ok", "fine", ""]],
                              "never_ran": True}],
        "diagnose.windows_crash": [[None, ""]],
        "autopilot.plan": [["feeder", "optiscaler", "bridge"]],
        "ctl_game.crash_is_this_session": [True], "ctl_game.fault_while_closing": [False],
        "ctl_game.fault_in_this_folder": [True], "ctl_game.note_closing_fault": ["closing note"],
        "ctl_game.waiting_verdict": [False], "ctl_game.crashed_waiting": ["It crashed while waiting."],
        "ctl_game.measure_session": [{"ms": 3}],
    }


def _req(gd, defaults, steps, over=None, prefs=None, all_=(0, 1, 2, 3, 4, 5, 6), game=None, page="library",
         backdrops=()):
    ans = dict(defaults)
    ans.update(over or {})
    return {"op": "run", "games": gd, "answers": ans, "prefs": prefs or {}, "all": [{"g": i} for i in all_],
            "game": game, "page": page, "steps": steps, "backdrops": list(backdrops)}


def _g(i):
    return {"g": i}


def _scenarios(gd):
    """(name, steps, overrides, prefs, extra) - each run under every
    perturbation below."""
    alpha_dir = str(Path(gd[0]["exe"]).parent)
    b = str(Path(gd[0]["folder"]).parent)
    f = [str(Path(x["folder"])) for x in gd]
    rows_cached = [[[f[0], gd[0]["exe"]], [True, "feeder", "beta", "beta", False, ""]],
                   [[f[1], gd[1]["exe"]], False],
                   [[f[2], gd[2]["exe"]], [True, "native", "stable", "reliable", True, "EAC"]]]
    cache = {"games": [_g(0), _g(1), _g(2)], "rows": rows_cached, "changed": [_g(2)]}
    loaded = {"pre": [["call", "load_cached"], SETTLE]}
    W = lambda p: str(Path(p))  # noqa: E731
    return [
        ("snap", [SNAP], {}, None, {}),
        ("scan_full", [["call", "scan", True], ["jobs"], SNAP, ["pump"], SNAP, SETTLE, SNAP], {}, None, {}),
        ("scan_quick", [["call", "scan"], SETTLE, SNAP], {"library.load": [cache]}, None, {}),
        ("scan_busy", [["set", "busy", True], ["call", "scan"], ["set", "busy", False], ["set", "scanning", True],
                       ["call", "scan"], SNAP], {}, None, {}),
        ("load_cached", [["call", "load_cached"], SNAP, SETTLE, ["timers"], SNAP],
         {"library.load": [cache], "video.known": [_g(4)]}, None, {}),
        ("load_cached_none", [["call", "load_cached"], SNAP], {}, None, {}),
        # ctl-library-row: a hand-edited cache row that is not six values
        ("load_cached_badrow", [["call", "load_cached"], SNAP, SETTLE, SNAP],
         {"library.load": [dict(cache, rows=[[[f[0], gd[0]["exe"]], [True, "feeder"]],
                                             [[f[2], gd[2]["exe"]], [True, "native", "s", "r", True, "EAC", 7]]])]},
         None, {}),
        ("load_cached_stale", [["call", "load_cached"], SETTLE, SNAP, ["call", "update_targets"]],
         {"library.load": [cache], "components.stale_counts": [{alpha_dir: 2, f[2]: 1}]}, None, {}),
        ("sorts", [["call", "set_sort", "name"], ["call", "set_sort", "name"], ["call", "set_sort", "source"],
                   ["call", "visible"], ["call", "set_sort", "api"], ["call", "visible"],
                   ["call", "set_sort", "status"], ["call", "visible"], ["call", "set_sort", "route"],
                   ["call", "visible"], ["call", "set_arch", "64"], ["call", "counts"], ["call", "set_arch", "32"],
                   ["call", "visible"], ["call", "set_hidden", _g(0), True], ["call", "counts"],
                   ["set", "show_hidden", True], ["call", "counts"], ["call", "set_hidden", _g(0), False], SNAP],
         {"library.load": [cache]}, None, loaded),
        ("filters", [["call", "set_filter", x] for x in ("installed", "working", "needs a look", "update", "bogus")]
         + [["call", "visible"], ["call", "set_filter", "all"], ["call", "set_query", "  ALPHA  steam "],
            ["call", "visible"], ["call", "set_query", "\u00e7"], ["call", "visible"], SNAP],
         {"library.load": [cache]}, None, loaded),
        ("verdict_cards", [["set", "verdicts", {alpha_dir: {"ok": True, "fps": 61.5}, f[2]: {"ok": False},
                                                W(gd[4]["folder"]): {}}],
                           SNAP, ["set", "stale", {alpha_dir: 3}], SNAP], {"library.load": [cache]}, None, loaded),
        ("cover", [["call", "cover", _g(0), 300, 450], ["call", "cover", _g(0), 300, 450], ["jobs"], ["pump"],
                   ["call", "cover", _g(0), 300, 450], ["call", "cover", _g(1), 30, 45], SETTLE,
                   ["pick", "banner", 0], ["timers"], SNAP],
         {"imaging.picture": [None, None], "imaging.exe_icon": ["icon", None]}, None, {}),
        ("cover_icon", [["call", "cover", _g(1), 101, 77], SETTLE, ["pick", "banner", 1], ["art", f[1]],
                        ["pump"], SNAP], {"art.find": [{"accent": None, "cover": None}]}, None,
         {"backdrops": [f"{f[1]}|1x1", "other|2"]}),
        ("pictures", [["call", "picture_items", _g(0)], ["call", "choose_picture", _g(0), "hero"],
                      ["call", "choose_picture", _g(0), "cover"], ["call", "choose_picture", _g(0), "logo"],
                      ["call", "choose_picture", _g(0), "bogus"], ["call", "reset_pictures", _g(0)], SETTLE, SNAP],
         {"art.peek": [{"chosen": True}], "dialog": ["C:/p.png", "", "C:\\q.jpg"],
          "art.choose": ["", "too small"]}, None, {}),
        ("art_msg", [["set", "game", _g(0)], ["art", f[0]], ["pump"], ["timers"], SNAP], {}, None,
         {"backdrops": [f"{f[0]}|1", f"{f[1]}|1"]}),
        ("update_all", [["call", "update_all"], SETTLE, SNAP],
         {"library.load": [cache], "components.stale_counts": [{alpha_dir: 2}]}, None, loaded),
        ("update_all_many", [["set", "stale", {alpha_dir: 1, f[2]: 1, W(gd[4]["folder"]): 1}],
                             ["set", "game", _g(0)], ["call", "update_all"], SETTLE, SNAP],
         {"library.load": [cache],
          "installer.install": [{"warnings": ["w"]}, {"warnings": [
              "The install finished and its files are in place, but no record was saved.\n\nThe disk is full."]}],
          "du.load_cache": [{"games": {"x": {}}}]}, None, loaded),
        ("update_all_none", [["call", "update_all"], ["set", "stale", {f[2]: 1}], ["call", "update_all"],
                             ["set", "busy", True], ["call", "update_all"], SNAP], {"library.load": [cache]}, None,
         loaded),
        ("pick_folder", [["call", "pick_folder"], ["call", "pick_folder"], SETTLE, ["timers"], SNAP],
         {"dialog": ["", b.replace("\\", "/") + "/added/"]}, {"manual_folders": [b + "\\other"]}, {}),
        ("pick_same", [["call", "pick_folder"], SNAP], {"dialog": [f[0]], "games.manual": [_g(0)]},
         {"hidden_games": [f[0]]}, {}),
        ("pick_noexe", [["call", "pick_folder"], SNAP], {"dialog": [f[3]], "games.manual": [_g(3)]}, None, {}),
        # rename: the shown name, kept in prefs by the folder as Windows compares names
        ("rename", [["call", "shown_name", _g(0)], ["call", "rename_game", _g(0), "  My Alpha  "],
                    ["call", "shown_name", _g(0)], ["call", "renamed", _g(0)], ["call", "set_query", "my alp"],
                    ["call", "visible"], ["call", "set_query", "alpha"], ["call", "visible"],
                    ["call", "set_query", ""], ["call", "set_sort", "name"], ["call", "visible"],
                    ["call", "rename_game", _g(0), "My Alpha"], ["call", "rename_game", _g(1), "Beta"],
                    ["call", "shown_name", _g(1)], ["call", "rename_game", _g(1), " Beta "],
                    ["call", "renamed", _g(1)], ["call", "rename_game", _g(0), ""], ["call", "shown_name", _g(0)],
                    ["call", "renamed", _g(0)], ["call", "rename_game", _g(2), "zz"],
                    ["call", "rename_game", _g(2), "	"], ["call", "shown_name", _g(3)], SNAP],
         {"library.load": [cache]},
         {"game_names": {f[1].lower(): "Pre Beta", "bad": 5, f[3].lower(): "  ", f[2]: "Case Kept"}}, loaded),
        ("rename_hostile", [["call", "shown_name", _g(0)], ["call", "rename_game", _g(0), "A"], SNAP], {},
         {"game_names": [f[0].lower(), "x"]}, {}),
        # remove: a game added by hand leaves the added folders, a scanned one is hidden
        ("remove", [["call", "remove_game", _g(7)], ["call", "remove_game", _g(0)], ["call", "remove_game", _g(6)],
                    ["call", "hidden"], SNAP, ["call", "scan"], SETTLE, SNAP, ["call", "load_cached"], SNAP,
                    ["call", "scan", True], SETTLE, SNAP],
         {"library.load": [{"games": [_g(0), _g(7), _g(6)], "rows": [], "changed": []}],
          "games.quick_scan": [{"gs": [_g(0), _g(1), _g(7)], "fresh": []}]},
         {"manual_folders": [f[7].upper(), 5, f[6].replace(BS, "/") + "/", "relative" + BS + "x"],
          "hidden_games": [f[7]], "game_names": {f[7].lower(): "Mine", f[0].lower(): "Kept"}},
         {"all_": (0, 1, 2, 6, 7)}),
        ("remove_kept", [["call", "remove_game", _g(7)], SNAP], {}, {"manual_folders": [f[6]]},
         {"all_": (6, 7)}),
        ("manual_scan", [["call", "scan", True], SETTLE, SNAP],
         {"games.manual": [_g(7), {"raise": "OSError", "msg": "x"}]},
         {"manual_folders": [f[7], f[2], "relative\\x", 5, b + "\\missing", f[6], f[7].upper()]}, {}),
        ("shared", [["call", "load_shared"], SETTLE, ["call", "shared_line", _g(0)], ["call", "shared_line", _g(1)],
                    SNAP], {}, None, {}),
        ("scanfail_rate", [["call", "scan", True], SETTLE, SNAP],
         {"games.scan_all": [{"raise": "RateLimited", "msg": "GitHub says slow down\nline two"}]}, None, {}),
        ("scanfail_empty", [["call", "scan", True], SETTLE, SNAP],
         {"games.scan_all": [{"raise": "Unavailable", "msg": "   "}]}, None, {}),
        ("rows", [["call", "row_of", _g(0)], ["call", "row_of", _g(0)], SETTLE, ["call", "row_of", _g(0)],
                  ["call", "forget_row", _g(0)], ["call", "row_of", _g(0)], ["call", "forget_row", None],
                  ["call", "_read_rows", [_g(0), _g(3), _g(1)]], ["call", "hidden"], ["call", "verdict_of", _g(0)],
                  ["call", "have_library"], ["call", "remember_library"], SETTLE, SNAP], {}, None, {}),
        # dlss
        ("dlss_scan", [["call", "dlss_scan"], ["jobs"], SNAP, ["pump"], ["call", "dlss_update_all"], SETTLE, SNAP],
         {}, None, {"page": "dlss"}),
        ("dlss_partial", [["call", "dlss_due"], ["call", "dlss_scan"], SETTLE, SNAP],
         {"du.load_cache": [{"at": 999990.0, "games": {f[0]: {"stamp": 1.0, "entries": []}, "k": 5},
                             "seen": [f[0]], "newest": {"dlss": {"version": "1"}}}],
          "du.newest": [{"raise": "OSError", "msg": "offline"}]}, None, {}),
        ("dlss_wait", [["set", "scanning", True], ["call", "dlss_scan", True], ["call", "dlss_scan"], ["timers"],
                       ["set", "scanning", False], ["timers"], SETTLE, SNAP], {}, None, {}),
        ("dlss_busy", [["set", "busy", True], ["call", "dlss_scan"], ["call", "dlss_background"],
                       ["call", "dlss_update", _g(0)], ["set", "busy", False], ["call", "dlss_background"], SETTLE,
                       ["timers"], SNAP], {}, None, {}),
        ("dlss_ac", [["call", "dlss_scan"], SETTLE, ["call", "dlss_update", _g(0)], ["call", "dlss_update", _g(0)],
                     SETTLE, ["call", "dlss_line", _g(0)], ["call", "dlss_line_quiet", _g(0)], SNAP],
         {"du.anticheat_info": [["EasyAntiCheat", "eac.sys"]], "ask": [False, True]}, None, {}),
        ("dlss_held", [["call", "dlss_scan"], SETTLE, ["call", "dlss_toggle_hold", _g(1)],
                       ["call", "dlss_update", _g(1), ["dlss"]], ["call", "dlss_update", _g(1)], SETTLE, SNAP],
         {"du.held": [True], "ask": [False, True]}, None, {"game": 1}),
        ("dlss_fail", [["call", "dlss_scan"], SETTLE, ["call", "dlss_update", _g(0)], SETTLE,
                       ["call", "dlss_restore", _g(1)], SETTLE, SNAP],
         {"du.update": [{"rep": {"done": ["a.dll  1 -> 2"], "error": "X is running in " + f[0] + "\\bin and "
                                 + f[0] + "/y and " + f[0], "refused": "running"}}],
          "du.restore": [{"raise": "PermissionError", "msg": "denied\nmore"}]}, None, {"page": "dlss", "game": 0}),
        ("dlss_from_game", [["set", "dlss_scanning", True], ["call", "dlss_update_from_game", _g(0)],
                            ["set", "dlss_scanning", False], ["call", "dlss_scan"], ["set", "dlss_pending", f[0]],
                            SETTLE, SNAP], {}, None, {}),
        ("dlss_reread", [["call", "dlss_scan"], SETTLE, ["call", "dlss_reread", _g(0)],
                         ["call", "dlss_reread", _g(0)], ["call", "dlss_reread", _g(2)], ["call", "dlss_reread", None],
                         ["call", "dlss_reread", _g(1)], ["set", "dlss_scanning", True], ["jobs"], ["pump"],
                         ["set", "dlss_scanning", False], SETTLE, ["call", "dlss_recheck_running"], SETTLE, SNAP],
         {"du.running": ["", "", "", "alpha.exe"]}, None, {}),
        ("dlss_many", [["call", "dlss_scan"], SETTLE, ["call", "dlss_update_all"], SETTLE, SNAP],
         {"du.update": [{"rep": {"error": "boom"}}, {"rep": {"notes": ["a note"]}}, {"rep": {}}]}, None,
         {"all_": (0, 1, 2, 3, 4, 5, 6, 7)}),
        ("dlss_hostile", [["call", "dlss_due"], ["call", "dlss_line", _g(0)], ["call", "dlss_scan"], SETTLE, SNAP],
         {"du.load_cache": [{"at": "x", "games": [1], "order": [[1]], "seen": "ab"}]}, None, {}),
        ("dlss_hostile2", [["call", "dlss_line", _g(0)], ["call", "dlss_recheck_running"], SETTLE,
                           ["call", "dlss_update_all"], SNAP],
         {"du.load_cache": [{"at": 999999.0, "games": {f[0]: {"entries": [{"rel": "a", "family": ["x"]}]},
                                                       f[1]: {"entries": "xy", "running": 0},
                                                       f[5]: {"entries": [{"version": "1.0", "rel": None,
                                                                           "family": "dlssd"}, 7]}},
                             "newest": {"dlssd": {"version": "9"}, "dlss": 3},
                             "order": [f[5], f[5], 4]}]}, None, {}),
        # DLSS 5 on any window
        ("mirror_first", [["call", "mirror_state"], ["call", "mirror_look"], SETTLE, ["call", "mirror_state"], SNAP,
                          ["call", "mirror_go"], ["call", "mirror_go"], ["jobs"], SNAP, ["pump"], ["timers"],
                          ["call", "mirror_state"], SETTLE, ["timers"], SETTLE, ["timers"], SETTLE, SNAP],
         {}, None, {"page": "video"}),
        ("mirror_refused", [["call", "mirror_look"], SETTLE, ["call", "mirror_state"], ["call", "mirror_go"], SNAP,
                            ["timers"], SETTLE, ["timers"], SETTLE, ["call", "mirror_state"], ["call", "mirror_go"],
                            SETTLE, SNAP, ["call", "mirror_go"], SETTLE, SNAP],
         {"mirror.running_game": ["Cyberpunk2077.exe", "Cyberpunk2077.exe", "", "", "", "Game.exe"],
          "mirror.ready": [True],
          "mirror.start": [{"raise": "MirrorError", "msg": "no window is called 'x' - open ones: 'a'"}]},
         None, {"page": "video"}),
        ("mirror_misc", [["call", "mirror_go"], ["call", "mirror_look"], SETTLE, ["set", "mirror_target", ""],
                         ["call", "mirror_go"], ["set", "mirror_target", "window: Notepad"], ["set", "busy", True],
                         ["call", "mirror_go"], ["set", "busy", False], ["call", "mirror_go"], SETTLE, SNAP,
                         ["call", "mirror_go"], SETTLE, ["call", "mirror_go"], SETTLE, ["call", "mirror_state"],
                         ["call", "mirror_go"], ["call", "mirror_stop"], ["timers"], SETTLE, SNAP],
         {"mirror.ready": [False],
          "mirror.install": [{"prog": [[3, "x"]]}, {"raise": "InstallError", "msg": "the feeder could not be fetched"},
                             {}],
          "mirror.prepare": [{"g": {"g": 7}}, {"g": {"g": 7}}, {"raise": "PermissionError", "msg": ""}]},
         None, {"page": "library"}),
        # video
        ("video_setup", [["call", "video_setup"], ["call", "video_setup"], ["jobs"], ["pump"], ["timers"],
                         SETTLE, SNAP], {"page.paint_progress": [True, False]}, None, {"page": "video"}),
        ("video_setup_other", [["call", "video_setup"], ["call", "video_setup"], SETTLE, ["timers"], SNAP],
         {"ask": [False], "dialog": ["", "D:/players/new"]}, None, {}),
        ("video_known", [["call", "video_setup"], ["call", "video_open_player"],
                         ["call", "video_play_url", "  https://youtu.be/x  "],
                         ["call", "video_play_url", ""], ["call", "video_play_url", "nope"],
                         ["call", "video_open_file"], ["call", "video_open_file"], ["call", "video_download", ""],
                         SETTLE, ["call", "video_render"], ["call", "video_render"], SETTLE,
                         ["call", "video_folder", "downloads"], ["call", "video_folder", "processed"],
                         ["call", "video_toggle"], ["call", "video_toggle"], ["call", "player"],
                         ["call", "video_download", "https://youtu.be/dl"], SETTLE, SNAP],
         {"video.known": [_g(4)], "video.clipboard_url": ["https://example.com/" + "v" * 100, None],
          "dialog": ["C:/videos/a.mkv", "", "C:/videos/r.mp4"], "video.toggle_nr": [False, True],
          "video.has_ffmpeg": [False]}, None, {}),
        ("video_none", [["call", "video_open_player"], ["call", "video_play_url", "https://x"],
                        ["call", "video_download", "https://x"], ["call", "video_render"],
                        ["call", "video_folder", "x"], ["call", "capture_start", "webcam"], ["call", "list_sources"],
                        ["call", "player"], SNAP], {}, None, {}),
        ("video_beta", [["call", "video_play_url", "https://a"], ["call", "video_render"],
                        ["call", "video_download", "https://a"], ["set", "video_busy", "rendering"],
                        ["call", "video_download", "https://a"], ["call", "video_render"], SNAP],
         {"video.known": [_g(1)]}, None, {}),
        ("capture", [["call", "list_sources"], SETTLE, ["call", "capture_start", "webcam"], SETTLE, ["timers"],
                     ["set", "camera", "camX"], ["call", "capture_start", "screen"], SETTLE, ["timers"],
                     ["call", "capture_stop"], SNAP],
         {"video.known": [_g(4)], "video.feed_frames_since": [[5, True], [1, False]],
          "video.capture_frames_sent": [0, 4]}, None, {}),
        ("capture_none", [["set", "screen", ""], ["call", "capture_start", "screen"],
                          ["call", "capture_start", "webcam"], ["call", "list_sources"], SETTLE, SNAP],
         {"video.known": [_g(4)], "video.list_cameras": [{"raise": "OSError", "msg": "no ffmpeg"}],
          "video.list_screens": ["ab"]}, None, {}),
        # watch
        ("watch_refresh", [["call", "watch_refresh"], ["call", "watch_on"], SNAP], {}, None, {}),
        ("watch_off", [["call", "watch_refresh"], SNAP], {"lookout.set_games": [0]}, {"watch_games": False}, {}),
        ("watch_menu", [["call", "toggle_watch"], ["pick", "menu", 0], ["call", "toggle_watch"],
                        ["call", "toggle_watch"], ["call", "toggle_watch"], ["pick", "menu", 1], ["pick", "menu", 2],
                        ["pick", "menu", 3], ["pick", "menu", 9], SNAP], {"lookout.count": [0, 2]},
         {"watch_background": 1}, {}),
        ("look", [["call", "watch_refresh"], ["look", "started", alpha_dir], ["pump"], ["call", "is_running", _g(0)],
                  ["look", "started", f[2]], ["pump"], ["look", "closed", alpha_dir], SETTLE,
                  ["pick", "toast", 0], ["timers"], ["set", "support", 1], ["timers"], SNAP], {}, None, {"game": 0}),
        ("look_crash", [["look", "closed", alpha_dir], SETTLE, ["pick", "toast", 1], SNAP],
         {"diagnose.windows_crash": [[{"module": "nvngx.dll", "exe": "alpha.exe"}, "said"]],
          "diagnose.analyse": [{"ran": True, "verdict": "Working.", "findings": []}]}, None, {"game": 0}),
        ("look_crash2", [["look", "closed", alpha_dir], ["look", "closed", f[2]], SETTLE, SNAP],
         {"diagnose.windows_crash": [[{"module": "", "exe": "alpha.exe"}, "said"]]}, None, {"game": 0}),
        ("look_wait", [["look", "closed", alpha_dir], SETTLE, SNAP],
         {"diagnose.windows_crash": [[{"module": "x.dll"}, "s"]], "ctl_game.waiting_verdict": [True],
          "diagnose.analyse": [{"ran": False, "verdict": FAIL, "never_ran": False,
                                "findings": [["warn", "a", "play once and check again"], ["bad", "b", ""]]}]},
         None, {"game": 0}),
        ("look_closing", [["look", "closed", alpha_dir], SETTLE, SNAP],
         {"diagnose.windows_crash": [[{"module": "x.dll"}, "s"]], "ctl_game.fault_while_closing": [True]}, None, {}),
        ("look_job", [["set", "busy", True], ["look", "closed", alpha_dir], ["pump"], ["set", "action", "install"],
                      ["set", "game", _g(0)], ["look", "closed", f[0] + "\\bin\\"], ["pump"],
                      ["set", "busy", False], ["set", "dlss_job", f[0]], ["look", "closed", alpha_dir],
                      ["pump"], ["set", "dlss_job", None], ["look", "closed", alpha_dir], ["jobs"],
                      ["set", "busy", True], ["set", "action", ""], ["pump"], ["call", "_job_on", "C:\\nowhere"],
                      ["look", "closed", "C:\\nowhere"], SETTLE, SNAP], {}, None, {}),
        ("look_plans", [["look", "closed", alpha_dir], SETTLE, ["look", "closed", f[2]], SETTLE,
                        ["call", "try_next", _g(0), "optiscaler"], ["set", "busy", True],
                        ["call", "try_next", _g(0), "bridge"], ["set", "busy", False], ["timers"], SNAP],
         {"diagnose._manifest": [{"path": "optiscaler", "api": "DX12"}, {}]},
         {"autopilot_plans": {alpha_dir: {"routes": ["feeder", "optiscaler", "bridge"], "tried": ["feeder"]},
                              "bad": 5, f[2]: {"routes": "feeder", "tried": "opti"}}}, {"game": 0}),
        ("try_wait", [["call", "try_next", _g(0), "bridge"], ["timers"], ["clock", 1000000.0, 600.0], ["timers"],
                      ["call", "try_next", _g(1), "x"], ["set", "game", _g(0)], ["timers"],
                      ["call", "try_next", _g(0), "a"], ["call", "try_next", _g(0), "b"], ["set", "support", 1],
                      ["set", "busy", True], ["set", "action", "dlss"], ["timers"], ["timers"], SNAP], {},
         {"autopilot_plans": {alpha_dir: {"routes": ["a", "b", "bridge"], "tried": []}}}, {}),
        ("check_wait", [["call", "check_game", _g(0)], ["timers"], ["clock", 1000000.0, 600.0], ["timers"],
                        ["call", "check_game", _g(1)], ["set", "game", _g(0)], ["timers"],
                        ["call", "check_game", _g(0)], ["call", "try_next", _g(0), "b"], ["call", "check_game", _g(0)],
                        ["set", "support", 1], ["set", "busy", True], ["set", "action", "dlss"], ["timers"],
                        ["call", "check_game", _g(0)], ["set", "busy", False], ["timers"], ["timers"], SNAP], {},
         {"autopilot_plans": {alpha_dir: {"routes": ["a", "b", "bridge"], "tried": []}}}, {}),
        ("look_rest", [["look", "closed", alpha_dir], SETTLE, ["pick", "toast", 0], ["timers"], ["set", "support", 1],
                       ["timers"], ["look", "closed", alpha_dir], SETTLE, ["pick", "toast", 1], ["timers"],
                       ["set", "support", 1], ["timers"], SNAP],
         {"diagnose._manifest": [{"path": "feeder", "api": "DX12"}]},
         {"autopilot_plans": {alpha_dir: {"routes": ["feeder", "optiscaler", "bridge", 5], "tried": ["feeder", []]}}},
         {"game": 0}),
        ("look_one_left", [["look", "closed", alpha_dir], SETTLE, ["pick", "toast", 0], SNAP],
         {"diagnose._manifest": [{"path": "optiscaler", "api": "DX12"}]},
         {"autopilot_plans": {alpha_dir: {"routes": ["feeder", "optiscaler", "bridge"], "tried": ["feeder"]}}},
         {"game": 0}),
        ("tray", [["call", "on_close"], ["look", "closed", alpha_dir], SETTLE, ["tray", "open"], ["pump"],
                  ["timers"], ["tray", "bogus"], ["tray", "quit"], ["pump"], SNAP], {},
         {"watch_background": True}, {"game": 0}),
        ("tray_set", [["set", "hidden_to_tray", True], ["call", "on_close"], ["set", "hidden_to_tray", True],
                      ["look", "closed", alpha_dir], SETTLE, SNAP], {"tray.show": [False, True]},
         {"watch_background": True}, {}),
        ("close_plain", [["call", "on_close"], SNAP], {"shell.remember_window": [{"raise": "OSError", "msg": "x"}]},
         {"watch_background": False}, {}),
        ("look_unknown", [["look", "started", "C:\\x\\y"], ["look", "closed", "C:\\x\\y"], SETTLE, SNAP], {}, None,
         {}),
        # the in-game tab's 'record' request, looked for once a second while the game runs
        ("clip_poll", [["look", "started", alpha_dir], ["pump"], ["timers"], SETTLE, ["timers"], SETTLE, ["timers"],
                       SETTLE, ["timers"], SETTLE, ["look", "started", "C:\\x\\y"], ["pump"], ["timers"], SETTLE,
                       ["look", "closed", alpha_dir], ["timers"], SETTLE, ["timers"], SNAP],
         {"clip.poll": [{"log": ["capture: GDI, libx264"], "ret": "C:\\Videos\\Alpha 1.mp4"}, None, {"ret": ""},
                        {"raise": "ValueError", "msg": ""}]}, None, {}),
        ("look_feeder", [["look", "closed", alpha_dir], SETTLE, ["look", "closed", f[1]], SETTLE, SNAP],
         {"diagnose.analyse": [{"ran": True, "verdict": "Working.", "findings": [["warn", "w", ""]]}],
          "diagnose._manifest": [{"path": "feeder", "dxvk": False}, {"path": "optiscaler"}]},
         None, {"game": 0, "all_": (0, 1, 2)}),
    ]


def _perturb(d):
    """Answer overrides each scenario runs under: every core call raising,
    and the hostile and cancel answers."""
    keys = sorted(k for k in d if k not in ("ask", "dialog"))
    out = [("base", {}, None)]
    for k in keys:
        out.append((f"raise {k}", {k: [{"raise": "OSError", "msg": f"{k} failed\nsecond line"}]}, None))
    out += [
        ("rate scan", {"games.scan_all": [{"raise": "RateLimited", "msg": "rate"}],
                       "games.quick_scan": [{"raise": "Unavailable", "msg": "down"}],
                       "video.prepare": [{"raise": "RateLimited", "msg": "slow"}]}, None),
        ("value err", {"installer.check_supported": [{"raise": "ValueError", "msg": ""}],
                       "du.update": [{"raise": "RuntimeError", "msg": ""}],
                       "installer.install": [{"raise": "InstallError",
                                              "msg": "Nothing of it was left.\n\nThe file is locked."}]}, None),
        ("cancel", {"ask": [False], "dialog": [""]}, None),
        ("unsupported", {"installer.check_supported": [[False, "no"]], "installer.reliability": [["stable", ""]]},
         None),
        ("experimental", {"installer.reliability": [["experimental", ""]],
                          "anticheat.detect": [{"present": True, "summary": "EAC found"}]}, None),
        ("odd level", {"installer.reliability": [["weird", ""]]}, None),
        ("short tuple", {"installer.check_supported": [[True]], "gpu.detect": [[1, 2, 3]]}, None),
        ("no sm", {"gpu.detect": [[None, None]], "dlss.detect": [{"recommended": "native"}]}, None),
        ("manifest odd", {"diagnose._manifest": [{"api": "DX11", "dxvk": True}, None,
                                                 {"api": "DX9", "proxy": "(vulkan layer)"}]}, None),
        ("no answers", {"du.scan": [[]], "games.scan_all": [{}], "lookout.count": [0], "lookout.set_games": [0],
                        "covers.undecided": [False], "community.fetch": [[1]], "art.find": [{}]}, None),
        ("hostile prefs", {}, {"games_arch": 64, "games_sort": [["name"], 1], "hidden_games": "abc",
                               "last_verdicts": [1], "autopilot_plans": [], "watch_games": 0,
                               "manual_folders": {"C:\\x": 1}}),
        ("prefs set", {}, {"games_arch": "32", "games_sort": ["status", True], "hidden_games": [1, "x"],
                           "last_verdicts": {"x": 1}, "watch_games": True, "watch_background": True}),
        ("prefs sort", {}, {"games_sort": ["route", 0], "games_arch": "all"}),
        ("prefs raise", {"prefs.set_": [{"raise": "OSError", "msg": "ro"}]}, None),
        ("stale", {"components.stale_counts": [{"x": 1}], "library.FILE.is_file": [True]}, None),
    ]
    return out


def scripts(base: Path, games_: list[Path]):
    gd = _fixtures(base)
    d = _defaults(gd)
    pert = _perturb(d)
    for _name, steps, over, prefs, extra in _scenarios(gd):
        pre = extra.get("pre") or []
        kw = {k: v for k, v in extra.items() if k in ("game", "page", "all_", "backdrops")}
        for _pname, pover, pprefs in pert:
            o = dict(over)
            o.update(pover)
            p = dict(prefs or {})
            p.update(pprefs or {})
            yield _req(gd, d, pre + steps, o, p, **kw)
    # this machine's game folders, read only: installed, stamps, cards
    real = []
    for g in games_:
        try:
            m = games.manual(g)
        except Exception:
            continue
        real.append(dict(name=str(m.name), folder=str(m.folder), exe=str(m.exe) if m.exe else "",
                         bitness=m.bitness, api=m.api, source="Steam"))
    if real:
        idx = list(range(len(real)))
        rd = dict(d)
        rd["games.scan_all"] = [{"gs": [_g(i) for i in idx]}]
        for _pname, pover, pprefs in pert[:1] + pert[-12:]:
            yield _req(real, rd, [["call", "scan", True], SETTLE, SNAP, ["call", "dlss_scan"], SETTLE,
                                  ["call", "watch_refresh"], ["call", "dlss_update_all"], SETTLE, SNAP],
                       dict(pover), pprefs, all_=idx)
            yield _req(real, rd, [["call", "load_cached"], SNAP] + [["look", "closed", r["folder"]] for r in real]
                       + [SETTLE, SNAP],
                       dict(pover, **{"library.load": [{"games": [_g(i) for i in idx], "rows": [], "changed": []}]}),
                       pprefs, all_=idx, game=0)


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
# Python twins of the port's fixes, patched onto the mixin classes for
# py_fixed only.

def _fx_dlss():
    old = CD.DlssControl.dlss_row

    def clean(data):
        if not isinstance(data, dict):
            return data
        gm = data.get("games")
        out = dict(data, games={})
        if isinstance(gm, dict):
            for k, info in gm.items():
                if isinstance(info, dict):
                    info = dict(info)
                    ents = info.get("entries")
                    if ents and not isinstance(ents, list):
                        info.pop("entries")
                    elif isinstance(ents, list):
                        info["entries"] = [dict(d, family=None) if isinstance(d, dict) and isinstance(
                            d.get("family"), (list, dict)) else d for d in ents]
                out["games"][k] = info
        return out

    def row(self, g):
        st = self.dlss_state
        self.dlss_state = lambda: clean(st())
        try:
            return old(self, g)
        finally:
            del self.dlss_state
    CD.DlssControl.dlss_row = row
    return lambda: setattr(CD.DlssControl, "dlss_row", old)


def _fx_library():
    old = CL.LibraryControl._card

    def card(self, g):
        ro = self.row_of
        r = ro(g)
        if r is not None and r is not False and not (isinstance(r, (list, tuple)) and len(r) == 6):
            self.row_of = lambda _g: False
            try:
                return old(self, g)
            finally:
                del self.row_of
        return old(self, g)
    CL.LibraryControl._card = card
    return lambda: setattr(CL.LibraryControl, "_card", old)


def _fx_watch():
    olds = {n: getattr(CW.WatchControl, n) for n in ("next_route", "try_next")}

    def lst(v):
        return [x for x in v if isinstance(x, str)] if isinstance(v, list) else []

    def wrap(old):
        def f(self, g, *a, **k):
            key = str(g.install_dir)
            plan = self.plans.get(key)
            if not isinstance(plan, dict):
                return old(self, g, *a, **k)
            fixed = dict(plan, routes=lst(plan.get("routes")), tried=lst(plan.get("tried")))
            if fixed == plan:
                return old(self, g, *a, **k)
            real = self.plans
            tmp = dict(real)
            tmp[key] = fixed
            self.plans = tmp
            try:
                return old(self, g, *a, **k)
            finally:
                now = self.plans
                self.plans = real
                if now.get(key) is not fixed:
                    real[key] = now.get(key)
        return f
    for n, o in olds.items():
        setattr(CW.WatchControl, n, wrap(o))
    return lambda: [setattr(CW.WatchControl, n, o) for n, o in olds.items()]


TWINS = [("ctl-dlss-scan", _fx_dlss), ("ctl-library-row", _fx_library), ("ctl-watch-plan", _fx_watch)]


def _with(fixes, req):
    undo = [f() for _, f in fixes]
    try:
        return py_answer(req)
    finally:
        for u in reversed(undo):
            u()


def py_fixed(req):
    ans = _with(TWINS, req)
    orig = py_answer(req)
    if ans == orig:
        return None
    for fid, f in TWINS:
        if _with([(fid, f)], req) != orig:
            return {"id": fid, "ans": ans}
    return {"id": "+".join(t[0] for t in TWINS), "ans": ans}
