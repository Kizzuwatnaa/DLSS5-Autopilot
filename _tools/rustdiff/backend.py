r"""The window controllers over the REAL core: core/ on the Python side,
rust/crates/backend (probe-backend) on the Rust side.

The questions are the controller scripts of ctl_game.py (and ctl.py), with
the scripted core answers dropped: every core call goes to the real
module, and both sides record each call, its arguments and its answer
(["call", name, args], ["ret", name, answer]) besides everything the
window was told. Install scripts on installer.py's preview folders, with
its hand-made component archives in the download cache and its fake
network, put real installs and uninstalls through the page.

Each question runs in a fresh process on each side (a Python worker,
a probe child), in a side folder of its own made from one template:
LOCALAPPDATA, APPDATA and USERPROFILE point inside it, so settings,
caches, profiles, the own-fg store, sightings and the standalone log are
all scratch. Every path of the side is spelled "{side}" in the answers,
and the whole side tree (sizes and hashes) is compared after the run.

Never touched: a real game folder for writing (install, uninstall, the
autopilot, enable_nr and feedcfg.write refuse any folder outside the side
with PermissionError on both sides), the real registry (the installer's
seams - fake winreg, graphics preferences in memory - are set around the
install calls exactly as installer.py sets them), the network (a fake
urlopen / Fake fetcher answers), and launching (the autopilot's popen
raises OSError "the diff launches nothing").
"""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

from . import ROOT

MARK = "dlss5-rustdiff-backend"
NO_LAUNCH = "the diff launches nothing"
OUTSIDE = "the diff writes nothing outside its scratch folder"
WRITERS = ("installer.install", "installer.uninstall", "autopilot.run", "autopilot.start", "optiscaler.enable_nr",
           "feedcfg.write", "installer.repair", "installer.rollback", "installer.remember_working",
           "benchmark.request", "benchmark.cancel", "autopilot.steam_shortcut")
INSTALLS = ("installer.install", "installer.uninstall", "autopilot.run", "installer.repair", "installer.rollback")
# calls that start a program of their own (ffmpeg): refused on both sides
LAUNCHES = ("clip.record",)
CALLBACKS = ("on_step", "on_prog", "on_log", "log")


def core_names() -> set:
    """The backend's call table (calls.rs NAMES): only these are core calls;
    every other module attribute (tables, pure helpers) runs unrecorded on
    both sides."""
    import re
    def table(f, const):
        src = (ROOT / "rust" / "crates" / "backend" / "src" / f).read_text(encoding="utf-8")
        return set(re.findall(r'"([^"]+)"', src[src.index(const):src.index("];", src.index(const))]))
    # v30.rs V30_NAMES: recorded on the Rust side only where a crate goes
    # through core.call (autopilot.probe_verdict on entry); one it calls
    # directly (dlss::built_in_nr) is not, so it is not recorded here either
    called = set()
    for f in (ROOT / "rust" / "crates").rglob("*.rs"):
        if "backend" not in f.parts:
            called |= set(re.findall(r'call\(\s*"([^"]+)"', f.read_text(encoding="utf-8", errors="replace")))
    return table("calls.rs", "pub const NAMES") | (table("v30.rs", "pub const V30_NAMES") & called)


# ================================================================ the side folders

def _wipe(d: Path) -> None:
    import stat
    if not d.exists():
        return
    for dp, dirs, files in os.walk(d):
        for n in dirs + files:
            try:
                os.chmod(Path(dp) / n, stat.S_IWRITE)
            except OSError:
                pass
    shutil.rmtree(d, ignore_errors=True)


def _prepare(template: Path, side: Path) -> None:
    _wipe(side)
    shutil.copytree(template, side, copy_function=shutil.copy2)
    for sub in ("lad", "appdata", "home"):
        (side / sub).mkdir(exist_ok=True)


def _env(side: Path) -> dict:
    from rustdiff import log_dir
    log_dir()                       # DLSS5_LOG_DIR set before the worker copies os.environ
    env = dict(os.environ)
    env.update(LOCALAPPDATA=str(side / "lad"), APPDATA=str(side / "appdata"), USERPROFILE=str(side / "home"),
               PYTHONIOENCODING="utf-8")
    return env


_SPARE: dict = {}


def _worker(side: Path):
    # -I drops the user site-packages, and APPDATA points into the side
    # folder anyway: the parent's user site is added by hand so the worker
    # has what the parent has (Pillow, which the release build bundles;
    # without it sharecard.make answered CardError and Rust drew the card).
    import site
    user = site.getusersitepackages() if site.ENABLE_USER_SITE else ""
    code = ("import sys, site; sys.path[:0] = [%r, %r]; import os; os.path.isdir(%r) and site.addsitedir(%r); "
            "from rustdiff import backend; backend.worker()"
            % (str(ROOT), str(ROOT / "_tools"), user, user))
    return subprocess.Popen([sys.executable, "-I", "-c", code], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            env=_env(side), text=True, encoding="utf-8")


def py_answer(req: dict):
    side_py, side_rs = Path(req["side_py"]), Path(req["side_rs"])
    if MARK not in str(side_py) or MARK not in str(side_rs):
        return {"err": "no side folder"}
    tpl = Path(req["template"])
    _prepare(tpl, side_py)
    _prepare(tpl, side_rs)          # the probe runs in it next, untouched until then
    if req.get("prefs") is not None:
        for side in (side_py, side_rs):
            f = side / "lad" / "dlss5-autopilot" / "settings.json"
            f.parent.mkdir(parents=True, exist_ok=True)
            f.write_text(json.dumps(req["prefs"]), encoding="utf-8")
    if req.get("lad_src"):
        src = Path(req["lad_src"].replace("{side}", str(tpl)))
        for side in (side_py, side_rs):
            if src.is_dir():
                shutil.copytree(src, side / "lad", dirs_exist_ok=True, copy_function=shutil.copy2)
    p = _SPARE.pop(str(side_py), None) or _worker(side_py)
    try:
        out, _ = p.communicate(json.dumps(req), timeout=180)
    except subprocess.TimeoutExpired:
        p.kill()
        p.communicate()
        out = json.dumps({"err": "Timeout"})
    _SPARE[str(side_py)] = _worker(side_py)      # imports while the probe runs
    try:
        return json.loads(out.strip().splitlines()[-1])
    except (ValueError, IndexError):
        return {"err": "WorkerDied", "out": out[-400:]}


# ================================================================ the worker (one question, then exit)

def _inside(root: str, p) -> bool:
    r = os.path.abspath(root).rstrip("\\").lower()
    q = os.path.abspath(str(p)).rstrip("\\").lower()
    return bool(r) and (q == r or q.startswith(r + "\\"))


_STAMP = __import__("re").compile(r"(?<!\d)\d{8}T\d{6}Z")


def _now_marked(x, now):
    """A stamp written during the run (a record's mtime) as "<now>": each
    side writes it at its own moment."""
    if isinstance(x, (int, float)) and not isinstance(x, bool) and abs(x - now) < 3600:
        return "<now>"
    if isinstance(x, str) and _STAMP.search(x):
        # sharecard's file names: game-card-20261213T173106Z.png, the real clock
        import calendar
        import time as _t

        def mark(m):
            at = calendar.timegm(_t.strptime(m.group(), "%Y%m%dT%H%M%SZ"))
            return "<now>" if abs(at - now) < 3600 else m.group()
        x = _STAMP.sub(mark, x)
    if isinstance(x, str) and x.startswith("Traceback (most recent call last):\n"):
        # a traceback's frames are not the port's; installer.last_failure
        # keeps format_exc() in Python, the exception line in Rust
        return x.strip().splitlines()[-1] + "\n"
    if isinstance(x, list):
        return [_now_marked(v, now) for v in x]
    if isinstance(x, dict):
        return {k: _now_marked(v, now) for k, v in x.items()}
    return x


def _leave(a, root: str):
    import time
    a = _now_marked(a, time.time())
    text = json.dumps(a)
    for s in _spellings(root):
        text = text.replace(json.dumps(s)[1:-1], "{side}")
    return json.loads(text)


BS = chr(92)


def _spellings(root: str) -> list:
    """The side folder as text can hold it: as is, lower-cased, and each
    with its backslashes doubled (a JSON file's own escaping), longest first."""
    out = []
    for s in (root, root.lower()):
        out += [s.replace(BS, BS + BS), s]
    return out


CACHE_REL = "lad/dlss5-autopilot/cache/"


def _stamps_marked(b: bytes) -> bytes:
    """A file's own clock readings (a profile's "saved", an autotune row's
    "at") as <now>: each side writes them at its own second."""
    import re
    import time
    now = time.time()
    b = re.sub(rb"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d", b"<now>", b)
    return re.sub(rb"\b1\d{9}(?:\.\d+)?\b", lambda m: b"<now>" if abs(float(m.group()) - now) < 3600 else m.group(), b)


def _tree(root: Path):
    """[rel, size (-1 a folder), sha1[:16]] for everything under root; the
    download cache's archives by size only."""
    import hashlib
    out = []
    for dp, dirs, files in os.walk(root):
        for n in dirs:
            out.append([(Path(dp) / n).relative_to(root).as_posix() + "/", -1, ""])
        for n in files:
            p = Path(dp) / n
            rel = p.relative_to(root).as_posix()
            if rel.startswith(CACHE_REL):
                out.append([rel, p.stat().st_size, ""])
                continue
            try:
                b = p.read_bytes()
            except OSError:
                out.append([rel, p.stat().st_size, "locked"])
                continue
            n = len(b)
            if b[:8] == b"\x89PNG\r\n\x1a\n" and len(b) >= 24:
                # a picture by its pixel size: two encoders and font engines
                # never agree on the bytes (sharecard's own diff compares plans)
                out.append([rel, -2, "png %dx%d" % (int.from_bytes(b[16:20], "big"), int.from_bytes(b[20:24], "big"))])
                continue
            for s in _spellings(str(root)):
                b = b.replace(s.encode("utf-8"), b"{side}")
            b = _stamps_marked(b)
            out.append([rel, n, hashlib.sha1(b).hexdigest()[:16]])
    return sorted(out)


def retj(x):
    """A real answer as JSON: a dataclass as its fields (anticheat's Finding
    with the three properties the pages read), a set sorted."""
    import dataclasses
    from core import anticheat, games, installer, watch
    if x is None or isinstance(x, (bool, int, float, str)):
        return x
    if isinstance(x, games.Game):
        from .ctl_game import game_arg
        return game_arg(x)
    if isinstance(x, anticheat.Finding):
        return {"products": list(x.products), "evidence": list(x.evidence), "present": x.present,
                "summary": x.summary, "found": x.found}
    if isinstance(x, watch.Recorder):
        return None
    if dataclasses.is_dataclass(x) and not isinstance(x, type):
        d = {f.name: retj(getattr(x, f.name)) for f in dataclasses.fields(x)}
        if isinstance(x, installer.Report):
            d["preinstalled"] = sorted(set(x.preinstalled))
        return d
    if isinstance(x, Path):
        return str(x)
    if isinstance(x, (list, tuple)):
        return [retj(v) for v in x]
    if isinstance(x, (set, frozenset)):
        return sorted(retj(v) for v in x)
    if isinstance(x, dict):
        return {str(k): retj(v) for k, v in x.items()}
    if isinstance(x, BaseException):
        return [type(x).__name__, str(x)]
    return type(x).__name__


class World:
    """The question's world on the Python side (world.rs on the Rust one)."""

    def __init__(self, req):
        self.req = req
        self.depth = 0
        self.saved = None

    def enter(self):
        import urllib.request
        from .net import FakeNet
        self.fake = FakeNet((self.req.get("world") or {}).get("net"),
                            {"exc": {"cls": "URLError", "reason": "no network in the diff"}})
        urllib.request.urlopen = self.fake.urlopen
        from core import autopilot
        # Rust's net sleeps through its fetcher, which the fake answers
        import time
        import types
        from core import net, sources
        quick = types.SimpleNamespace(**{k: getattr(time, k) for k in dir(time) if not k.startswith("__")})
        quick.sleep = self.fake.sleep
        net.time = sources.time = quick
        # the autopilot's waits on a clock that moves only when slept on,
        # FAST times quicker (world.rs FastSys)
        vt = [1000.0]

        def vsleep(s):
            vt[0] += s * 25.0
        fast = types.SimpleNamespace(**{k: getattr(time, k) for k in dir(time) if not k.startswith("__")})
        fast.sleep, fast.monotonic = vsleep, lambda: vt[0]
        from core import watch
        watch.time = autopilot.time = fast
        from core import autopilot

        def no_launch(*a, **k):
            raise OSError(NO_LAUNCH)
        autopilot.child.popen = no_launch

    def seams(self, on):
        import time
        from core import gpupref
        from . import installer as idiff
        if on:
            w = dict(self.req.get("world") or {})
            w.pop("net", None)
            self.saved = (time.sleep, gpupref.backend)
            idiff.world({k: w[k] for k in ("running", "other_gpu", "reg", "elevated", "gpu", "no_dlss") if k in w})
            gpupref.backend = gpupref.Memory()
            time.sleep = self.fake.sleep
        else:
            idiff.world({})
            time.sleep, gpupref.backend = self.saved

    def writer_ok(self, name, args):
        if name not in WRITERS:
            return
        from core import games
        a0 = args[0] if args else None
        dirs = [a0.install_dir, a0.folder] if isinstance(a0, games.Game) else [a0] if a0 is not None else []
        if any(not _inside(self.req["side"], d) for d in dirs):
            raise PermissionError(OUTSIDE)

    def call(self, name, fn, args, kw):
        self.writer_ok(name, args)
        if name in LAUNCHES:
            raise OSError(NO_LAUNCH)
        around = name in INSTALLS
        if around:
            self.depth += 1
            if self.depth == 1:
                self.seams(True)
        try:
            return fn(*args, **kw)
        finally:
            if around:
                self.depth -= 1
                if self.depth == 0:
                    self.seams(False)


def worker():
    req = json.loads(sys.stdin.read())
    side = req["side_py"]
    lad = os.environ.get("LOCALAPPDATA", "")
    if MARK not in side or not _inside(side, lad):
        print(json.dumps({"err": "LOCALAPPDATA is not in the side folder"}))
        return
    esc = json.dumps(side)[1:-1]
    req = json.loads(json.dumps(req).replace("{side}", esc))
    req["side"] = side
    from rustdiff import log_dir
    log_dir()
    w = World(req)
    w.enter()
    try:
        if req["op"] == "script":
            run = _game_script(req, w)
        elif req["op"] == "ctl":
            run = _ctl_script(req, w)
        else:
            run = {"err": "unknown op"}
        a = {"ok": {"run": run, "files": _tree(Path(side))}}
    except Exception as e:      # the harness itself broke: say so, do not hide it
        import traceback
        a = {"err": "Harness", "tb": traceback.format_exc()[-2000:], "cls": type(e).__name__}
    print(json.dumps(_leave(a, side)))
    sys.stdout.flush()


# ================================================================ the game page

def _game_script(req, w: World):
    import types
    from core import diagnose as real_diag, net, sources, watch
    from . import ctl_game as cg_diff

    def jv(x):
        return cg_diff.jv(x)

    class Harness:
        def __init__(self, req_):
            self.rec = []

        def r(self, *a):
            self.rec.append(jv(list(a)))

        def real(self, name, fn, args, kw):
            cbs = {k: v for k, v in kw.items() if k in CALLBACKS}
            kw2 = {k: v for k, v in kw.items() if k not in CALLBACKS}
            shown = args[:3] if name == "autopilot.run" else args
            if name.startswith("log."):
                rec = [jv(args[0])] if name == "log.exception" else [jv(a) for a in args]
            else:
                rec = [jv(a) for a in shown] + ([jv(kw2)] if kw2 else [])
            self.r("call", name, rec)
            args = [real_diag.TAIL_FEED if a == "TAIL_FEED" else real_diag.TAIL_OPTI if a == "TAIL_OPTI"
                    else net.CACHE if a == "<cache>" else a for a in args]
            try:
                ret = w.call(name, fn, args, {**kw2, **cbs})
            except Exception as e:
                self.r("ret", name, {"err": type(e).__name__})
                raise
            self.r("ret", name, retj(ret))
            return ret

    class Real:
        """A module whose functions are recorded, then run for real."""

        def __init__(self, h, name, mod, consts=None, subs=None):
            self.__dict__.update(_h=h, _name=name, _mod=mod, _consts=consts or {}, **(subs or {}))

        def __getattr__(self, attr):
            if attr in self._consts:
                return self._consts[attr]
            full = f"{self._name}.{attr}"
            h = self._h
            if full == "time.time":
                clock = float(req.get("clock", 1700000000.5))
                def now():
                    h.r("call", full, [])
                    h.r("ret", full, clock)
                    return clock
                return now
            if full == "sources.last_fallback":
                h.r("call", full, [])
                v = getattr(self._mod, attr)
                h.r("ret", full, retj(v))
                return v
            if full == "watch.Recorder":
                def make(*a, **k):
                    rec = h.real(full, watch.Recorder, a, k)
                    return types.SimpleNamespace(add=lambda *a2, **k2: h.real("watch.Recorder.add", rec.add, a2, k2))
                return make
            real = getattr(self._mod, attr)
            if isinstance(real, type) or not callable(real) or full not in NAMES:
                return real
            return lambda *a, **k: h.real(full, real, a, k)

    import time as time_mod
    from core import (anticheat, autopilot, autotune, benchmark, clip, community, components, dlss, feedcfg, games,
                      gpu, gpupref, installer, log, mfg, optiscaler, ownfg, pe, prefs, probe, profiles, reengine,
                      reshade_ini, setcode, sharecard, vulkan, wincrash)
    from core.diagnose import chain

    def real_stubs(h, lad=None):
        R = lambda name, mod, **kw: Real(h, name, mod, **kw)  # noqa: E731
        return {
            "anticheat": R("anticheat", anticheat), "autopilot": R("autopilot", autopilot),
            "autotune": R("autotune", autotune), "community": R("community", community),
            "components": R("components", components),
            "diagnose": R("diagnose", real_diag, consts={"TAIL_FEED": "TAIL_FEED", "TAIL_OPTI": "TAIL_OPTI",
                                                         "model": real_diag.model},
                          subs={"chain": R("diagnose.chain", chain)}),
            "dlss": R("dlss", dlss), "feedcfg": R("feedcfg", feedcfg), "games": R("games", games),
            "gpu": R("gpu", gpu), "gpupref": R("gpupref", gpupref), "installer": R("installer", installer),
            "log": R("log", log), "net": R("net", net, consts={"CACHE": "<cache>"}),
            "optiscaler": R("optiscaler", optiscaler), "pe": R("pe", pe), "prefs": R("prefs", prefs),
            "profiles": R("profiles", profiles), "reengine": R("reengine", reengine),
            "reshade_ini": R("reshade_ini", reshade_ini), "sources": R("sources", sources),
            "watch": R("watch", watch), "wincrash": R("wincrash", wincrash), "_mfg": R("mfg", mfg),
            "ownfg": R("ownfg", ownfg), "_time": R("time", time_mod),
            "update": cg_diff.update, "video": cg_diff.video,
            # 3.0: recorded where calls.rs NAMES has the name (the page asks
            # it through its Core), run real unrecorded otherwise
            "probe": R("probe", probe), "benchmark": R("benchmark", benchmark), "setcode": R("setcode", setcode),
            "sharecard": R("sharecard", sharecard), "clip": R("clip", clip),
        }

    NAMES = core_names()
    orig_jv = cg_diff.jv

    def jv2(x):
        if isinstance(x, anticheat.Finding):
            return retj(x)
        return orig_jv(x)
    saved = (cg_diff.Harness, cg_diff.stubs, cg_diff.Stub, cg_diff.jv)
    cg_diff.Harness, cg_diff.stubs, cg_diff.jv = Harness, real_stubs, jv2
    cg_diff.Stub = lambda h, name, *a, **k: Real(h, name, vulkan) if name == "vulkan" else saved[2](h, name, *a, **k)
    try:
        req2 = dict(req)
        req2.pop("lad", None)
        return cg_diff.run(req2)
    finally:
        cg_diff.Harness, cg_diff.stubs, cg_diff.Stub, cg_diff.jv = saved


# ================================================================ the other four pages

def _ctl_script(req, w: World):
    """ctl.py's py_answer with every stub turned into a recorded real call
    (the names and arguments the stubs recorded, so probe-ctl's recording
    and the Rust RecB agree); the window's own pieces (art, imaging, the
    clipboard) and everything that launches refuse as the backend does."""
    import sys as _sys
    import threading
    import types
    import webbrowser
    import tkinter.filedialog as fd
    import core
    from core import (anticheat, autopilot, community, components, covers, diagnose, dlss, dlssupdate as du, games,
                      gpu, installer, library, log, lookout, mirror, prefs, update, video, watch)
    from core.ui import ctl_game as CG
    from core.ui import tray as tray_mod
    from . import ctl as C

    def in_update_all():
        f = _sys._getframe(2)
        while f is not None:
            if "update_all" in f.f_code.co_qualname:
                return True
            f = f.f_back
        return False

    def rc(name, args, fn, *a, **k):
        # update all's loop is one backend call on the Rust side (the
        # installer's own update_all): its inner calls are not recorded
        if not in_update_all():
            C.R.rec("core", name, *args)
        return fn(*a, **k)

    def refuse(name, args, exc):
        C.R.rec("core", name, *args)
        raise exc

    def launch(name, args):
        return refuse(name, args, OSError(NO_LAUNCH))

    def window(name, args):
        return refuse(name, args, RuntimeError(f"{name}: no window to ask"))

    def guard(g):
        if not (_inside(req["side"], g.install_dir) and _inside(req["side"], g.folder)):
            raise PermissionError(OUTSIDE)

    def du_update(g, families=None, allow_anticheat=False, progress=None):
        C.R.rec("core", "du.update", g, families, allow_anticheat)
        guard(g)
        return du.update(g, families, allow_anticheat=allow_anticheat)

    def du_restore(g):
        C.R.rec("core", "du.restore", g)
        guard(g)
        return du.restore(g)

    def install(g, opt, on_log=None):
        if not in_update_all():
            C.R.rec("core", "installer.install", g, opt)
        return w.call("installer.install", installer.install, [g, opt], {"on_log": on_log})

    class FileStub:
        def is_file(self):
            return rc("library.FILE.is_file", [], library.FILE.is_file)

    M = C.Mod
    prefs_m = M(prefs, {"set_": lambda k, v: rc("prefs.set_", [k, v], prefs.set_, k, v)})
    gm = M(games, {
        "scan_all": lambda progress=None: rc("games.scan_all", [], games.scan_all, progress),
        "quick_scan": lambda known, progress=None: rc("games.quick_scan", [list(known)], games.quick_scan, known,
                                                      progress),
        "enrich": lambda g: rc("games.enrich", [g], games.enrich, g),
        "same_exe_once": lambda gs: rc("games.same_exe_once", [list(gs)], games.same_exe_once, gs),
        "manual": lambda p: rc("games.manual", [str(p)], games.manual, p)})
    installer_m = M(installer, {
        "check_supported": lambda g: rc("installer.check_supported", [g], installer.check_supported, g),
        "reliability": lambda g, r: rc("installer.reliability", [g, r], installer.reliability, g, r),
        "options_from_manifest": lambda d: rc("installer.options_from_manifest", [str(d)],
                                              installer.options_from_manifest, d),
        "install": install,
        "last_failure": lambda d: rc("installer.last_failure", [str(d)], installer.last_failure, d)})
    gpu_m = types.SimpleNamespace(detect=lambda: rc("gpu.detect", [], gpu.detect),
                                  driver_version=lambda: rc("gpu.driver_version", [], gpu.driver_version))
    community_m = M(community, {"cached": lambda: rc("community.cached", [], community.cached),
                                "fetch": lambda: rc("community.fetch", [], community.fetch)})
    diagnose_m = M(diagnose, {
        "_manifest": lambda d: rc("diagnose._manifest", [str(d)], diagnose._manifest, d),
        "analyse": lambda d, lf: rc("diagnose.analyse", [str(d), lf], diagnose.analyse, d, lf),
        "windows_crash": lambda d, exe: rc("diagnose.windows_crash", [str(d), exe], diagnose.windows_crash, d, exe)})
    dlss_m = M(dlss, {"detect": lambda d, f, api, bits, sm, driver=None, shared=None, exe=None: rc(
        "dlss.detect", [str(d), str(f), api, bits, sm, driver, str(exe)], dlss.detect, d, f, api, bits, sm,
        driver=driver, shared=shared, exe=exe)})
    anticheat_m = types.SimpleNamespace(detect=lambda d, f: rc("anticheat.detect", [str(d), str(f)],
                                                                anticheat.detect, d, f))
    library_m = M(library, {
        "save": lambda gs, rows, ver, sm: rc("library.save", [list(gs), [[list(k), v] for k, v in rows.items()], sm],
                                             library.save, gs, rows, ver, sm),
        "load": lambda ver, sm: rc("library.load", [sm], library.load, ver, sm),
        "FILE": FileStub()})
    video_fns = {
        "known": lambda: rc("video.known", [], video.known),
        "default_dir": lambda: rc("video.default_dir", [], video.default_dir),
        "launch": lambda d, f=None: launch("video.launch", [str(d), f]),
        "clipboard_url": lambda root: launch("video.clipboard_url", []),
        "play_url": lambda d, u: launch("video.play_url", [str(d), u]),
        "has_ffmpeg": lambda d: rc("video.has_ffmpeg", [str(d)], video.has_ffmpeg, d),
        "toggle_nr": lambda: launch("video.toggle_nr", []),
        "list_cameras": lambda d: launch("video.list_cameras", [str(d)]),
        "list_screens": lambda: rc("video.list_screens", [], video.list_screens),
        "start_webcam": lambda d, t: launch("video.start_webcam", [str(d), t]),
        "start_screen": lambda d, t: launch("video.start_screen", [str(d), t]),
        "feed_frames_since": lambda d, t0: rc("video.feed_frames_since", [str(d), t0], video.feed_frames_since, d, t0),
        "capture_frames_sent": lambda: rc("video.capture_frames_sent", [], video.capture_frames_sent),
        "stop_webcam": lambda: rc("video.stop_webcam", [], video.stop_webcam),
        "prepare": lambda folder, on_prog=None, on_log=None: launch("video.prepare", [str(folder)]),
        "ensure_ffmpeg": lambda folder, on_prog=None, on_log=None: launch("video.ensure_ffmpeg", [str(folder)]),
        "download": lambda folder, u, full_quality=False, on_prog=None, on_log=None: launch(
            "video.download", [str(folder), u, full_quality]),
        "process": lambda folder, f, scale="native", style=0, on_prog=None, on_log=None: launch(
            "video.process", [str(folder), str(f), scale, style]),
    }
    video_m = M(video, video_fns)
    # DLSS 5 on any window: the readers run real, what copies, installs or
    # starts the helper refuses (as RecB's mirror_* in ctlrun.rs)
    mirror_m = M(mirror, {
        "default_dir": lambda: rc("mirror.default_dir", [], mirror.default_dir),
        "running_game": lambda: rc("mirror.running_game", [], mirror.running_game),
        "ready": lambda d: rc("mirror.ready", [str(d)], mirror.ready, d),
        "targets": lambda: rc("mirror.targets", [], mirror.targets),
        "prepare": lambda d, on_log=None: launch("mirror.prepare", [str(d)]),
        "start": lambda d, target: launch("mirror.start", [str(d), target])})
    cv_installer_m = M(installer, {"install": lambda g, opt, on_step=None, on_prog=None, on_log=None: launch(
        "mirror.install", [g])})
    du_m = M(du, {
        "load_cache": lambda: rc("du.load_cache", [], du.load_cache),
        "save_cache": lambda data: rc("du.save_cache", [data], du.save_cache, data),
        "scan": lambda g, fresh=False: rc("du.scan", [g, fresh], du.scan, g, fresh),
        "anticheat_info": lambda g: rc("du.anticheat_info", [g], du.anticheat_info, g),
        "running": lambda g, procs=None: rc("du.running", [g, "procs"], du.running, g, procs),
        "held": lambda g: rc("du.held", [g], du.held, g),
        "set_held": lambda g, on: rc("du.set_held", [g, on], du.set_held, g, on),
        "newest": lambda refresh=False: rc("du.newest", [refresh], du.newest, refresh=refresh),
        "update": du_update, "restore": du_restore})
    art_m = types.SimpleNamespace(
        listen=lambda fn: None, find=lambda g: window("art.find", [g]), peek=lambda g: window("art.peek", [g]),
        choose=lambda g, kind, p: window("art.choose", [g, kind, p]), reset=lambda g: window("art.reset", [g]),
        retry=lambda: window("art.retry", []), forget=lambda: window("art.forget", []))
    imaging_m = types.SimpleNamespace(
        picture=lambda p, w_, h, bg=None: window("imaging.picture", [str(p), w_, h]),
        exe_icon=lambda exe, size, bg: window("imaging.exe_icon", [str(exe), size]),
        brightness=lambda buf, k: f"{buf}*{k!r}",
        photo=lambda tk, b, w_, h, root=None: f"img({b},{w_}x{h})")
    log_m = types.SimpleNamespace(
        exception=lambda msg, e=None: rc("log.exception", [msg], log.exception, msg),
        write=lambda text, level="": rc("log.write", [text], log.write, text))
    clock = types.SimpleNamespace(time=lambda: C.R.clock, monotonic=lambda: C.R.mono)

    class FakeThread:
        def __init__(self, target=None, daemon=None):
            self.target = target

        def start(self):
            C.R.rec("spawn")
            C.R.jobs.append(self.target)
    thr = types.SimpleNamespace(Thread=FakeThread, Lock=threading.Lock)

    def format_exc():
        e = _sys.exc_info()[1]
        return f"Traceback (most recent call last):\n  File \"x\"\n{type(e).__name__}: {e}\n"
    tb = types.SimpleNamespace(format_exc=format_exc)
    watch_m = types.SimpleNamespace(procs=lambda: rc("watch.procs", [], watch.procs))
    autopilot_m = types.SimpleNamespace(plan=lambda rec_, opts, shared, g, klass="", driver="": rc(
        "autopilot.plan", [rec_, opts, g, klass, driver], autopilot.plan, rec_, opts, shared, g, klass=klass,
        driver=driver), probe_verdict=lambda g: rc("autopilot.probe_verdict", [g], autopilot.probe_verdict, g))
    # the in-game clip starts ffmpeg: refused
    clip_m = types.SimpleNamespace(poll=lambda target, on_log=None: launch("clip.poll", [str(target)]))
    theme = types.SimpleNamespace(**{k: getattr(C.CL.T, k) for k in dir(C.CL.T) if k.isupper()})
    theme.px = lambda n: n

    class RealLookout(lookout.Lookout):
        def __init__(self, on_event, *a, **k):
            super().__init__(on_event, *a, **k)
            self.cb = on_event      # ctl.py's "look" step fires it

        def set_games(self, gs):
            return rc("lookout.set_games", [list(gs or [])], super().set_games, gs)

        def start(self):
            # a real poller would see whatever runs on this PC: not started here
            C.R.rec("core", "lookout.start")

        def stop(self):
            return rc("lookout.stop", [], super().stop)

        def count(self):
            return rc("lookout.count", [], super().count)

    def cg_fn(name, fn, shown):
        return lambda *a: rc(f"ctl_game.{name}", shown(*a), fn, *a)
    table = {
        C.CL: dict(anticheat=anticheat_m, community=community_m, components=types.SimpleNamespace(
            stale_counts=lambda roots: rc("components.stale_counts", [list(roots)], components.stale_counts, roots)),
            diagnose=diagnose_m, dlss=dlss_m, games=gm, gpu=gpu_m, installer=installer_m, library=library_m,
            log=log_m, prefs=prefs_m, video=video_m, art=art_m, imaging=imaging_m, threading=thr, time=clock,
            traceback=tb, T=theme),
        C.CD: dict(du=du_m, log=log_m, watch=watch_m, threading=thr, time=clock),
        C.CV: dict(log=log_m, video=video_m, threading=thr, time=clock, traceback=tb, mirror=mirror_m,
                   installer=cv_installer_m),
        C.CW: dict(autopilot=autopilot_m, clip=clip_m, community=community_m, diagnose=diagnose_m, dlss=dlss_m, gpu=gpu_m,
                   installer=installer_m, log=log_m, prefs=prefs_m, threading=thr, time=clock, T=theme,
                   Lookout=RealLookout, Tray=C.FakeTray,
                   crash_is_this_session=cg_fn("crash_is_this_session", CG.crash_is_this_session,
                                               lambda c, d: [str(d)]),
                   fault_while_closing=cg_fn("fault_while_closing", CG.fault_while_closing, lambda d, c: [str(d)]),
                   fault_in_this_folder=cg_fn("fault_in_this_folder", CG.fault_in_this_folder,
                                              lambda c, d: [str(d)]),
                   note_closing_fault=cg_fn("note_closing_fault", CG.note_closing_fault, lambda r, c: []),
                   waiting_verdict=cg_fn("waiting_verdict", CG.waiting_verdict, lambda r: []),
                   crashed_waiting=cg_fn("crashed_waiting", CG.crashed_waiting, lambda m: [m])),
    }
    C.R = C.Run(req)
    saved = []
    patches = [(fd, "askopenfilename", lambda title="", parent=None, filetypes=(): (
                  C.R.rec("view", "askopenfilename", title, [list(t) for t in filetypes]), C.R.answer("dialog"))[1]),
               (fd, "askdirectory", lambda title="", parent=None: (
                  C.R.rec("view", "askdirectory", title), C.R.answer("dialog"))[1]),
               (webbrowser, "open", lambda p: C.R.rec("view", "open_folder", p)),
               (core, "covers", types.SimpleNamespace(undecided=lambda: rc("covers.undecided", [], covers.undecided))),
               (tray_mod, "Tray", C.FakeTray)]
    for mod, names in table.items():
        for k, v in names.items():
            patches.append((mod, k, v))
    for mod, k, v in patches:
        saved.append((mod, k, getattr(mod, k, None)))
        setattr(mod, k, v)
    _ = update
    try:
        a = C.make_app(req)
        a._measure_session = lambda folder, route, n: rc("ctl_game.measure_session", [str(folder), route, n],
                                                        CG.GameControl._measure_session, folder, route, n)
        if req.get("page"):
            a.shell.page = a.shell.pages.get(req["page"])
        a.all_games = C.R.refs(req.get("all"))
        if req.get("game") is not None:
            a.game = C.R.ref({"g": req["game"]})
        for st in req.get("steps") or []:
            C.step(a, st)
        return C.R.ev
    finally:
        for mod, k, v in reversed(saved):
            setattr(mod, k, v)
        C.R = None


# ================================================================ the questions

def _rewrite(x, old: str, new: str):
    if isinstance(x, str):
        return x.replace(old, new)
    if isinstance(x, list):
        return [_rewrite(v, old, new) for v in x]
    if isinstance(x, dict):
        return {k: _rewrite(v, old, new) for k, v in x.items()}
    return x


def _world():
    from core import gpu
    from . import installer as idiff
    name, sm = gpu.detect()
    return {"net": idiff._inst_net(), "gpu": [name, sm], "running": [], "other_gpu": "", "reg": {"entries": []},
            "elevated": False}


def _install_games(base: Path, tpl: Path):
    """installer.py's preview folders, copied into the template; the games
    as the side sees them."""
    from . import installer as idiff
    out = []
    for key, root, exe, top in idiff._pv_folders_cached(base):
        for api, bits in (("DX11", 64), ("DX12", 64), ("Vulkan", 64), ("DX9", 32)):
            g, src = idiff._side_game(key, root, exe, top, api, bits)
            for s, rel in src:
                if Path(s).is_dir() and not (tpl / rel).exists():
                    shutil.copytree(s, tpl / rel, copy_function=shutil.copy2)
            g["name"] = f"{key} {api}"
            if "exe" in g:
                g["candidates"] = [g["exe"]]
            out.append((key, api, g))
    return out


ROUTES = ["feeder", "native", "optiscaler", "renodx", "upstream", "standalone", "remix", "bridge", "uplift", "amd", "foveated"]


def _install_scripts(igs):
    picks = {"empty", "foreign-dxgi", "second-reshade", "hand-opti"}
    for i, (key, api, g) in enumerate(igs):
        if key not in picks and i % 5:
            continue
        for ri, r in enumerate(ROUTES):
            if key not in picks and (i + ri) % 3:
                continue
            yield [g], [["enter", 0], ["route", r], ["preview"], ["install"], ["diagnose"], ["versions"],
                        ["uninstall"]]
        yield [g], [["enter", 0], ["install"], ["install"], ["uninstall"], ["uninstall"]]
        yield [g], [["enter", 0], ["autopilot"], ["uninstall"]]
        yield [g], [["enter", 0], ["start"], ["share"], ["apply_tune"]]
        yield [g], [["enter", 0], ["route", "optiscaler"], ["set", "workres", 50], ["install"], ["apply_tune"],
                    ["save_profile"], ["load_profile", "mine"], ["delete_profile"], ["uninstall"]]


def requests(base: Path, games: list[Path]):
    from . import ctl_game as cg_diff
    from . import installer as idiff
    tpl = base / "template"
    fx = tpl / "fx"
    fx.mkdir(parents=True)
    side_py, side_rs = base / "py", base / "rs"
    world = _world()
    # the download cache: the hand-made archives, where net.CACHE is
    cache = tpl / "lad" / "dlss5-autopilot" / "cache"
    shutil.copytree(idiff._comp(base / "comp"), cache, copy_function=shutil.copy2)
    seen = set()

    def q(op, d):
        r = {"clock": 1700000000.5, **d, "op": op, "template": str(tpl), "side_py": str(side_py),
             "side_rs": str(side_rs), "world": world}
        key = json.dumps({k: v for k, v in r.items() if k != "core"}, sort_keys=True)
        if key in seen:
            return None
        seen.add(key)
        return r

    for r in cg_diff.requests(fx, games):
        if r.get("op") != "script":
            continue
        r = _rewrite(r, str(tpl), "{side}")
        r.pop("core", None)
        lad = r.pop("lad", None)
        if lad:
            # the standalone log belongs under the side's own LOCALAPPDATA
            r["lad_src"] = lad
        x = q("script", r)
        if x:
            yield x
    from . import ctl as ctl_diff
    cfx = tpl / "cfx"
    cfx.mkdir()
    for r in ctl_diff.requests(cfx, games):
        r = _rewrite(r, str(tpl), "{side}")
        r["answers"] = {k: v for k, v in (r.get("answers") or {}).items() if "." not in k}
        steps = json.dumps(r.get("steps"))
        real = [g for g in r.get("games") or [] if "{side}" not in str(g.get("folder"))]
        if real and "update_all" in steps:
            continue        # update all would install into this PC's games
        x = q("ctl", r)
        if x:
            yield x
    for gs, steps in _install_scripts(_install_games(base, tpl)):
        x = q("script", {"games": gs, "steps": steps, "view": {}, "init": {"sm": world["gpu"][1]}})
        if x:
            yield x


# fix round: the recorded proofs (PORTING.md "Fixed in the port")
def FIXED(base):
    from . import load_fixed
    return load_fixed("backend", base)
