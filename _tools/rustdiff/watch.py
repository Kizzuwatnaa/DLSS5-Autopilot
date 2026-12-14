r"""core/watch.py against the port, in two halves.

Live, read only: the process table, image paths and module lists of
processes running on this machine now - System, Idle, protected services
(refused), explorer, this python, the probe itself, a pid that does not
exist. Nothing is killed, injected or written.

Interpretation, on process tables and module lists the request describes
(over real files in the fixture folder, this machine's game folders, and a
snapshot of this machine's own process table): which processes belong to a
folder and in what order (#191), which of our files are loaded, which are
loaded from elsewhere and which are missing - System32's copy beside a
loaded proxy (#232 #238), the 64-bit helper's own folder, optional files in
a subfolder, the game's own nvngx (#740), bin\ (#224) - settle() over old
records, the sightings file (missing, corrupt, BOM, a folder, hidden, over
40 entries, wrong types in "at"), and Recorder._run and wait_for driven by
a scripted clock.
"""
from __future__ import annotations

import contextlib
import ctypes
import json
import os
import sys
from pathlib import Path

from core import pe, watch

from . import make_pe, touch

REAL_RECORD = Path(os.environ.get("LOCALAPPDATA", "")) / "dlss5-autopilot" / "sightings.json"
SYS32 = r"C:\Windows\System32"
WOW = r"C:\Windows\SysWOW64"


# ----------------------------------------------------------------- the fake

def _proc(v):
    return watch.Proc(int(v[0]), int(v[1]), v[2], v[3])


def _pj(p):
    return [p.pid, p.ppid, p.name, p.path] if p is not None else None


def _lj(l):
    return [l.pid, l.exe, list(l.paths), l.refused]


def _sj(s):
    return {"proc": _pj(s.proc), "loaded": _lj(s.loaded), "ours": list(s.ours),
            "elsewhere": list(s.elsewhere), "missing": list(s.missing), "graphics": list(s.graphics)}


class _Clock:
    def __init__(self, fake):
        self.f = fake

    def monotonic(self):
        return self.f.clock

    def time(self):
        return self.f.wall

    def sleep(self, s):
        self.f.sleeps.append(s)
        self.f.clock += s
        self.f.wall += s
        if len(self.f.sleeps) >= self.f.max_sleeps and self.f.rec is not None:
            self.f.rec._stop = True


class Fake:
    def __init__(self, req, rec=None):
        if isinstance(req.get("snaps"), list):
            self.snaps = [[_proc(p) for p in s] for s in req["snaps"]]
        else:
            self.snaps = [[_proc(p) for p in req.get("procs", [])]]
        self.calls = 0
        self.mods = req.get("modules") or {}
        self.clock = req.get("clock", 1000.0)
        self.wall = req.get("wall", 1.7e9)
        self.sleeps = []
        self.max_sleeps = req.get("max_sleeps", 50)
        self.rec = rec

    def procs(self):
        i = self.calls
        self.calls += 1
        if not self.snaps:
            return []
        return list(self.snaps[min(i, len(self.snaps) - 1)])

    def modules(self, pid):
        v = self.mods.get(str(pid))
        if v is None:
            return watch.Loaded(pid=pid, refused="gone")
        return watch.Loaded(pid=pid, exe=v[0], paths=[x for x in v[1] if isinstance(x, str)], refused=v[2])


@contextlib.contextmanager
def patched(fake, record=None):
    saved = (watch.procs, watch.modules, watch.time, watch.RECORD)
    watch.procs, watch.modules, watch.time = fake.procs, fake.modules, _Clock(fake)
    if record is not None:
        watch.RECORD = record
    try:
        yield
    finally:
        watch.procs, watch.modules, watch.time, watch.RECORD = saved


@contextlib.contextmanager
def env(req):
    keys = ("SystemRoot", "windir")
    saved = {k: os.environ.get(k) for k in keys}
    for k in keys:
        if k in (req.get("env") or {}):
            v = req["env"][k]
            if isinstance(v, str):
                os.environ[k] = v
            else:
                os.environ.pop(k, None)
    try:
        yield
    finally:
        for k, v in saved.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v


def _attrs(p: Path, bits: int):
    ctypes.windll.kernel32.SetFileAttributesW(str(p), bits)


def record_setup(req) -> Path:
    import shutil
    p = Path(req["record"])
    if p.is_file():
        _attrs(p, 0x80)
        p.unlink()
    shutil.rmtree(p, ignore_errors=True)
    with contextlib.suppress(OSError):
        p.parent.mkdir(parents=True, exist_ok=True)
    if req.get("record_dir"):
        p.mkdir(parents=True, exist_ok=True)
    elif req.get("record_hex") is not None:
        p.write_bytes(bytes.fromhex(req["record_hex"]))
    if req.get("record_hidden"):
        _attrs(p, 0x2)
    return p


def record_after(p: Path):
    _attrs(p, 0x80)
    try:
        return p.read_bytes().hex()
    except OSError:
        return None


def _sighting(v):
    l = v["loaded"]
    return watch.Sighting(proc=_proc(v["proc"]),
                          loaded=watch.Loaded(pid=l[0], exe=l[1], paths=list(l[2]), refused=l[3]),
                          ours=list(v["ours"]), elsewhere=list(v["elsewhere"]),
                          missing=list(v["missing"]), graphics=list(v["graphics"]))


def _err(e):
    return {"err": type(e).__name__}


def py_answer(req: dict):
    with env(req):
        return _answer(req)


def _answer(req):
    op = req["op"]
    if op == "live_proc":
        return {"ok": _pj(next((p for p in watch.procs() if p.pid == req["pid"]), None))}
    if op == "live_image":
        return {"ok": watch._image_path(req["pid"])}
    if op == "live_modules":
        return {"ok": _lj(watch.modules(req["pid"]))}
    if op == "by_name":
        return {"ok": watch.Loaded(pid=1, paths=list(req["paths"])).by_name(req["name"])}
    if op == "graphics_of":
        return {"ok": watch.graphics_of(watch.Loaded(pid=1, paths=list(req["paths"])))}
    if op == "under":
        return {"ok": watch._under(req["path"], Path(req["folder"]))}
    if op == "same_file":
        return {"ok": watch._same_file(req["a"], Path(req["b"]))}
    if op == "windows_file":
        return {"ok": watch._windows_file(req["path"])}
    if op == "other_process":
        return {"ok": watch._other_process(req["rel"])}
    if op == "normcase":
        return {"ok": os.path.normcase(req["s"])}
    if op == "process_names":
        a, b = watch.process_names(req["files"])
        return {"ok": [sorted(a), sorted(b)]}
    if op == "essential":
        try:
            return {"ok": watch.essential(req["name"], req["proxy"], req["also"])}
        except Exception as e:
            return _err(e)
    if op == "from_folder":
        f = Fake(req)
        with patched(f):
            all_ = None if req.get("all_none") else f.snaps[0]
            got = watch.from_folder(Path(req["folder"]), all_, exe=req["exe"])
        return {"ok": {"procs": [_pj(p) for p in got], "calls": f.calls}}
    if op == "inspect":
        f = Fake(req)
        with patched(f):
            try:
                return {"ok": [_sj(s) for s in watch.inspect(Path(req["folder"]), req["ours"], exe=req["exe"])]}
            except Exception as e:
                return _err(e)
    if op == "settle":
        try:
            rec = json.loads(req["rec_text"])
        except Exception:
            return {"err": "JSONDecodeError"}
        return {"ok": json.dumps(watch.settle(rec, req["files"]))}
    if op == "remember":
        p = record_setup(req)
        f = Fake(req)
        f.wall = req["now"]
        e = None
        with patched(f, p):
            try:
                watch.remember(Path(req["folder"]), _sighting(req["sighting"]))
            except Exception as x:
                e = type(x).__name__
        return {"ok": e is None, "err": e, "record": record_after(p)}
    if op == "last_sighting":
        p = record_setup(req)
        with patched(Fake(req), p):
            try:
                r = {"ok": json.dumps(watch.last_sighting(Path(req["folder"]), req["since"]))}
            except Exception as x:
                r = _err(x)
        record_after(p)
        return r
    if op == "recorder_run":
        p = record_setup(req)
        r = watch.Recorder(req.get("every", 4.0), req.get("settle", 8.0))
        try:
            for folder, ours, exe in req["jobs"]:
                key = os.path.normcase(str(Path(folder)))
                r._want[key] = {"folder": Path(folder), "ours": list(ours or []), "exe": exe or ""}
        except Exception as x:
            return _err(x)
        f = Fake(req, r)
        with patched(f, p):
            r._run()
        return {"ok": {"sleeps": f.sleeps, "seen": [[k, t] for k, t in r._seen.items()],
                       "want": list(r._want), "calls": f.calls, "record": record_after(p)}}
    if op == "wait_for":
        f = Fake(req)
        script = req.get("ticks")
        log = []

        def tick(w, p):
            n = len(log)
            log.append([w, _pj(p)])
            if not script:
                return None
            return script[n] if n < len(script) else script[-1]
        with patched(f):
            try:
                got = {"ok": [_sj(s) for s in watch.wait_for(
                    Path(req["folder"]), req["ours"], exe=req["exe"], seconds=req.get("seconds", 300.0),
                    settle=req.get("settle", 6.0), tick=tick if isinstance(script, list) else None)]}
            except Exception as x:
                got = _err(x)
        return {"r": got, "ticks": log, "sleeps": f.sleeps, "calls": f.calls}
    return {"err": f"unknown op {op}"}


# ----------------------------------------------------------------- live

def live_requests():
    me = os.getpid()
    ps = watch.procs()
    pick: list[int] = [0, 4, me, 3, 0x7FFFFFF0]
    names = {"system", "registry", "smss.exe", "csrss.exe", "wininit.exe", "services.exe", "lsass.exe",
             "winlogon.exe", "dwm.exe", "explorer.exe", "msmpeng.exe", "probe-watch.exe", "conhost.exe",
             "sihost.exe", "taskhostw.exe", "fontdrvhost.exe", "audiodg.exe"}
    seen = {}
    for p in ps:
        n = p.name.lower()
        if n in names and seen.get(n, 0) < 2:
            seen[n] = seen.get(n, 0) + 1
            pick.append(p.pid)
    pick += [p.pid for p in ps if p.name.lower() == "svchost.exe"][:6]
    pick += [p.pid for p in ps if p.path and p.path.lower().startswith("c:\\program")][:10]
    for pid in dict.fromkeys(pick):
        yield {"op": "live_proc", "pid": pid}
        yield {"op": "live_image", "pid": pid}
        yield {"op": "live_modules", "pid": pid}


# ----------------------------------------------------------------- fixtures

def fixture_game(base: Path) -> Path:
    F = base / "Game Folder"
    make_pe(F / "Game.exe")
    make_pe(F / "Win64" / "Game-Win64-Shipping.exe")
    make_pe(F / "CrashHandler.exe")
    make_pe(F / "UnityCrashHandler64.exe")
    make_pe(F / "Launcher.exe")
    make_pe(F / "host64" / "dlss5-feed-host.exe")
    for rel in ("dxgi.dll", "d3d11.dll", "dlss5-feed.addon64", "renodx.addon32", "nvngx_dlssnr.dll",
                "nvngx_dlss.dll", "D3D12/D3D12Core.dll", "bin/d3d9.dll", "bin64/d3d9.dll",
                "host64/dxgi.dll", "host64/renodx-dlss5.addon64", "Engine/Plugins/nvngx_dlss.dll",
                "Sub Dir/\u00fcn\u00ef.dll", "OptiScaler/nvngx.dll", "Win64/dxgi.dll"):
        touch(F / rel, b"x")
    (F / "ReShade.ini").write_text("x")
    return F


OURS = [
    ["dxgi.dll", "ReShade.ini", "dlss5-feed.addon64", "nvngx_dlssnr.dll"],
    ["dxgi.dll", "D3D12/D3D12Core.dll", "bin/d3d9.dll", "bin64/d3d9.dll"],
    ["DXGI.DLL", "d3d11.dll", "nvngx_dlss.dll", "Engine/Plugins/nvngx_dlss.dll"],
    ["host64/dxgi.dll", "host64\\renodx-dlss5.addon64", "/host64/x.dll", "HOST64/y.dll", "dxgi.dll"],
    ["Win64\\dxgi.dll", "Win64/dxgi.dll", "\\dxgi.dll", "dxgi.dll/", "renodx.addon32"],
    ["a/bin/d3d9.dll", "Sub Dir/\u00fcn\u00ef.dll", "OptiScaler/nvngx.dll", "x.exe", "", "readme.txt"],
    [5, None, ["dxgi.dll"], {"a": 1}, "d3d11.dll", True],
    ["C:\\Elsewhere\\dxgi.dll", "..\\up\\d3d11.dll", "d3d12.dll"],
    [], None, "dxgi.dll", {"dxgi.dll": 1}, 0, 7, ("tuple.dll",),
]


def module_sets(F: Path) -> list[list]:
    f = str(F)
    return [
        [f + "\\Game.exe", f + "\\dxgi.dll", SYS32 + "\\dxgi.dll", SYS32 + "\\d3d11.dll",
         f + "\\dlss5-feed.addon64", SYS32 + "\\kernel32.dll"],
        [f + "\\Game.exe", SYS32 + "\\dxgi.dll", WOW + "\\D3D12Core.dll", f + "\\nvngx_dlssnr.dll"],
        [f.lower() + "\\DXGI.DLL", f.replace("\\", "/") + "/d3d11.dll", f + "\\Engine\\Plugins\\nvngx_dlss.dll",
         SYS32 + "\\nvngx_dlss.dll", "C:/Windows/System32/DriverStore/x/nvngx_dlssnr.dll"],
        [f + "\\D3D12\\D3D12Core.dll", "D:\\other\\D3D12Core.dll", f + "\\bin\\d3d9.dll",
         SYS32 + "\\d3d9.dll", f + "\\bin64\\d3d9.dll", SYS32 + "\\opengl32.dll", SYS32 + "\\vulkan-1.dll"],
        [f + "\\host64\\dxgi.dll", f + "\\renodx.addon32", f + "\\Win64\\dxgi.dll", SYS32 + "\\ddraw.dll",
         SYS32 + "\\d3d8.dll", SYS32 + "\\D3D10.dll", SYS32 + "\\d3d12.dll"],
        [f + "\\Sub Dir\\\u00fcn\u00ef.dll", f + "\\Sub Dir\\\u00dcN\u00cf.DLL", f + "\\OptiScaler\\nvngx.dll",
         "C:\\x\0y\\dxgi.dll", "relative\\dxgi.dll", "dxgi.dll"],
        [],
    ]


def proc_tables(F: Path) -> list[list]:
    f = str(F)
    out = "C:\\Other Store\\Game"
    return [
        [[10, 1, "Game.exe", f + "\\Game.exe"]],
        [[10, 1, "Launcher.exe", f + "\\Launcher.exe"], [11, 10, "Game.exe", out + "\\Game.exe"],
         [12, 11, "grandchild.exe", out + "\\gc.exe"], [13, 99, "unrelated.exe", "C:\\x\\u.exe"]],
        [[12, 11, "grandchild.exe", out + "\\gc.exe"], [11, 10, "Game.exe", out + "\\Game.exe"],
         [10, 1, "Launcher.exe", f + "\\Launcher.exe"]],
        [[20, 1, "CrashHandler.exe", f + "\\CrashHandler.exe"], [21, 1, "UnityCrashHandler64.exe",
                                                                 f + "\\UnityCrashHandler64.exe"],
         [22, 1, "Game-Win64-Shipping.exe", f + "\\Win64\\Game-Win64-Shipping.exe"],
         [23, 1, "Game.exe", f + "\\Game.exe"], [24, 1, "dlss5-feed-host.exe", f + "\\host64\\dlss5-feed-host.exe"]],
        [[30, 1, "Game.exe", ""], [31, 30, "child.exe", f + "\\child.exe"], [32, 1, "GAME.EXE", f.lower() + "\\game.exe"],
         [33, 1, "g.exe", f.replace("\\", "/") + "/g.exe"], [34, 1, "x.exe", f + "\\..\\Game Folder\\x.exe"],
         [35, 1, "y.exe", f + " 2\\y.exe"], [36, 31, "", ""], [37, 37, "self.exe", f + "\\self.exe"]],
        [],
    ]


def interp_requests(base: Path, F: Path):
    f = str(F)
    # pure helpers
    for s in ["A\u0130B", "\u1e9e", "\u03a3\u03a3", "C:/Windows/SYSTEM32", "", "\u00c0/\u0400", "a\0b",
              "\uff21", "MiXeD\\Case/Path", "\u2160"]:
        yield {"op": "normcase", "s": s}
    for rel in ["host64/x.dll", "HOST64\\x.dll", "/host64/x", "\\\\host64\\x", "host64", "host64/", "x/host64/y",
                "", "host64x/y", "//host64//y"]:
        yield {"op": "other_process", "rel": rel}
    names = ["dxgi.dll", "DXGI.DLL", "d3d9.dll", "x"]
    paths = [SYS32 + "\\dxgi.dll", "C:/x/DxGi.dll", "dxgi.dll", "C:\\a\\dxgi.dll\\", "C:dxgi.dll", "",
             "\\\\srv\\share\\dxgi.dll", "C:\\d3d9.dll"]
    for n in names:
        yield {"op": "by_name", "paths": paths, "name": n}
    for ms in module_sets(F):
        yield {"op": "graphics_of", "paths": ms}
    yield {"op": "graphics_of", "paths": paths}
    for o in OURS + [["bin/x.dll", "BIN/y.dll", "bin64\\z.dll", "a/b/c.dll", "/lead/x.dll", "x.DLL", "y.ADDON64"]]:
        yield {"op": "process_names", "files": o}
    for nm in ["nvngx_dlssnr.dll", "NVNGX_DLSSNR.DLL", "x.addon64", "y.ADDON32", "dxgi.dll", "d3d9.dll", None, 5,
               True, ["dxgi.dll"], "dlss5-probe.addon64", "DLSS5-Probe.addon32", "dlss5-probe.addon"]:
        for proxy in ["dxgi.dll", "DXGI.dll", "", None, 0, ["dxgi.dll"]]:
            for also in [None, [], ["D3D9.DLL"], "d3d9.dll", {"d3d9.dll": 1}, 5, 0, [None, 1.5]]:
                yield {"op": "essential", "name": nm, "proxy": proxy, "also": also}
    for p in [SYS32 + "\\dxgi.dll", "c:\\windows\\system32\\x", "C:/Windows/x", "C:\\Windows", "C:\\Windowsx\\a",
              "D:\\Windows\\x", "", "\\\\?\\C:\\Windows\\x", "C:\\WINDOWS\\\u0130"]:
        for e in [None, {"SystemRoot": "C:\\Windows"}, {"SystemRoot": "c:\\windows\\"},
                  {"SystemRoot": "C:/Windows/"}, {"SystemRoot": "", "windir": "D:\\Windows"},
                  {"SystemRoot": None, "windir": None}, {"SystemRoot": "D:\\Windows\\/"}]:
            r = {"op": "windows_file", "path": p}
            if e is not None:
                r["env"] = e
            yield r
    for a, b in [(f + "\\dxgi.dll", f + "\\dxgi.dll"), (f.lower() + "\\DXGI.DLL", f + "\\dxgi.dll"),
                 (f.replace("\\", "/") + "/dxgi.dll", f + "\\dxgi.dll"), (f + "\\x\\..\\dxgi.dll", f + "\\dxgi.dll"),
                 ("C:\\nope\\a.dll", "c:/NOPE/A.DLL"), ("dxgi.dll", "dxgi.dll"), ("C:\\x\0y", "C:\\x\0y"),
                 (f + "\\dxgi.dll", f + "\\d3d11.dll"), ("", ""), ("\u0130.dll", "i\u0307.dll")]:
        yield {"op": "same_file", "a": a, "b": b}
    for p, fo in [(f + "\\Game.exe", f), (f + "\\Game.exe", f + "\\"), (f.lower() + "\\game.exe", f),
                  (f + "\\Game.exe", str(F.parent)), (f + " 2\\x.exe", f), (f, f), (f + "\\..\\x.exe", f),
                  ("C:\\", "C:\\"), ("relative.exe", "."), ("C:\\x\0y\\a.exe", "C:\\x\0y"), ("", "")]:
        yield {"op": "under", "path": p, "folder": fo}
    # from_folder and inspect over the fixture folder
    folders = [f, f + "\\", f.lower(), f.replace("\\", "/"), str(F.parent), f + "\\nope", ""]
    exes = ["", "Game.exe", "GAME.EXE", "C:\\full\\path\\game.exe", "Launcher.exe", "dir/", "nomatch.exe"]
    mods_by = module_sets(F)
    for ti, table in enumerate(proc_tables(F)):
        for fo in folders:
            for exe in exes:
                yield {"op": "from_folder", "procs": table, "folder": fo, "exe": exe}
            yield {"op": "from_folder", "procs": table, "folder": fo, "exe": "", "all_none": True}
        for oi, ours in enumerate(OURS):
            for mi, ms in enumerate(mods_by):
                mods = {str(p[0]): [p[3], ms, ""] for p in table}
                if mi == len(mods_by) - 1 and table:
                    mods[str(table[0][0])] = ["", [], "the process is protected"]
                yield {"op": "inspect", "procs": table, "modules": mods, "folder": f, "ours": ours,
                       "exe": exes[(ti + oi + mi) % len(exes)]}
            yield {"op": "inspect", "procs": table, "modules": {}, "folder": f.lower(), "ours": ours, "exe": ""}


def game_requests(games: list[Path]):
    """This machine's games: their real executables as processes, their real
    DLLs (and System32's) as modules, their real file names as ours."""
    for g in games:
        try:
            exes = pe.find_game_exes(g)[:3]
        except Exception:
            exes = []
        if not exes:
            continue
        procs = [[100 + i, 1, e.name, str(e)] for i, e in enumerate(exes)]
        procs.append([200, 100, "child.exe", "C:\\Elsewhere\\child.exe"])
        try:
            dlls = sorted(p for p in exes[0].parent.iterdir() if p.suffix.lower() in (".dll", ".addon64"))[:20]
        except OSError:
            dlls = []
        rels = []
        for p in dlls:
            try:
                rels.append(str(p.relative_to(g)).replace("\\", "/"))
            except ValueError:
                pass
        sysl = [SYS32 + "\\" + p.name for p in dlls[:8]] + [SYS32 + "\\dxgi.dll", SYS32 + "\\d3d11.dll"]
        mods = {str(p[0]): [p[3], [str(d) for d in dlls] + sysl, ""] for p in procs}
        half = {str(p[0]): [p[3], sysl, ""] for p in procs}
        for exe in ("", exes[0].name):
            yield {"op": "from_folder", "procs": procs, "folder": str(g), "exe": exe}
            for ours in (rels, rels + ["dxgi.dll", "nvngx_dlssnr.dll", "host64/dxgi.dll"], rels[:3]):
                yield {"op": "inspect", "procs": procs, "modules": mods, "folder": str(g), "ours": ours, "exe": exe}
                yield {"op": "inspect", "procs": procs, "modules": half, "folder": str(g), "ours": ours, "exe": exe}


def snapshot_requests():
    """This machine's own process table, frozen, as the input."""
    ps = [[p.pid, p.ppid, p.name, p.path] for p in watch.procs()]
    folders = {str(Path(sys.executable).parent), "C:\\Windows", "C:\\Windows\\System32",
               str(Path(__file__).resolve().parents[2] / "rust" / "target" / "release"), "C:\\Program Files"}
    me = os.getpid()
    mine = watch.modules(me)
    mods = {str(me): [mine.exe, mine.paths, mine.refused]}
    for fo in sorted(folders):
        for exe in ("", "python.exe", "explorer.exe", "svchost.exe"):
            yield {"op": "from_folder", "procs": ps, "folder": fo, "exe": exe}
        yield {"op": "inspect", "procs": ps, "modules": mods, "folder": fo,
               "ours": ["python313.dll", "_ctypes.pyd", "kernel32.dll", "dxgi.dll", "vcruntime140.dll",
                        "DLLs/_ctypes.pyd", "DLLs/sqlite3.dll"], "exe": "python.exe"}


# ----------------------------------------------------------------- records

def records_requests(base: Path, F: Path):
    f = str(F)
    R = str(base / "rec" / "sightings.json")
    key = os.path.normcase(f)
    real = REAL_RECORD.read_bytes() if REAL_RECORD.is_file() else b"{}"
    many = {f"c:\\g{i}": {"at": 1.7e9 + (i * 7919) % 50, "exe": "x"} for i in range(45)}
    forty = {f"c:\\g{i}": {"at": 1.7e9 + i} for i in range(40)}
    many_mixed = dict(many)
    many_mixed["c:\\g3"] = {"at": "yesterday"}
    many_nondict = dict(forty)
    many_nondict["c:\\x"] = [1]
    many_types = {f"c:\\t{i}": {"at": v} for i, v in enumerate(
        [1, 2.5, True, False, 10 ** 30, -1e308, 1.7e9, 1.7e9, 0, None] * 5)}
    many_nan = dict(forty)
    many_nan["c:\\nan"] = {"at": float("nan")}
    many_noat = {f"c:\\n{i}": {} for i in range(41)}
    lists = {f"c:\\l{i}": {"at": [i % 3, i]} for i in range(42)}
    files = {
        "missing": None,
        "empty": b"",
        "bad": b"{not json",
        "bom": b"\xef\xbb\xbf" + json.dumps({key: {"at": 5}}).encode(),
        "list": b"[1, 2]",
        "utf16": json.dumps({key: {"at": 5}}).encode("utf-16"),
        "notutf8": b'{"\xff": 1}',
        "real": real,
        "forty": json.dumps(forty).encode(),
        "many": json.dumps(many).encode(),
        "many_mixed": json.dumps(many_mixed).encode(),
        "many_nondict": json.dumps(many_nondict).encode(),
        "many_types": json.dumps(many_types).encode(),
        "many_nan": json.dumps(many_nan).encode(),
        "many_noat": json.dumps(many_noat).encode(),
        "lists": json.dumps(lists).encode(),
        "dup_keys": ('{"%s": {"at": 1}, "%s": {"at": 2}, "z": 1}' % (key.replace("\\", "\\\\"),
                                                                    key.replace("\\", "\\\\"))).encode(),
        "crlf": json.dumps({key: {"at": 3e9, "ours": ["dxgi.dll"]}}, indent=1).replace("\n", "\r\n").encode(),
        "esc": json.dumps({key: {"at": 3e9, "name": "\u00fc\ud83d\ude00", "s": "\\udc80"}}).encode(),
        "big_int": ('{"%s": {"at": 1%s}}' % (key.replace("\\", "\\\\"), "0" * 400)).encode(),
        "neg_inf": ('{"%s": {"at": -Infinity}}' % key.replace("\\", "\\\\")).encode(),
        "at_types": None,
    }
    sight = [
        {"proc": [10, 1, "Game.exe", f + "\\Game.exe"], "loaded": [10, f + "\\Game.exe", ["a", "b"], ""],
         "ours": [f + "\\dxgi.dll", f.lower() + "\\DXGI.dll", f + "\\x\\dxgi.dll", "C:\\y\\b.addon64"],
         "elsewhere": ["z", "a", "a", "m", "b", "c", "d", "e", "f", "g", "h"], "missing": ["q", "a", "q"],
         "graphics": ["d3d11.dll", "dxgi.dll"]},
        {"proc": [10, 1, "\u00dcn.exe", ""], "loaded": [10, "", [], "the process is protected"],
         "ours": [], "elsewhere": [], "missing": ["dxgi.dll"], "graphics": []},
    ]
    for name, blob in files.items():
        for si, s in enumerate(sight):
            for fo in (f, f.lower() + "\\", "C:\\g3"):
                r = {"op": "remember", "record": R, "folder": fo, "sighting": s, "now": 1.75e9 + si}
                if blob is not None:
                    r["record_hex"] = blob.hex()
                yield r
        for fo in (f, f.upper(), "c:\\g3", "c:\\t4", "c:\\nan", "C:\\n1"):
            for since in (0.0, 1.7e9, 1.7e9 + 61, 3e9, -1e300):
                r = {"op": "last_sighting", "record": R, "folder": fo, "since": since}
                if blob is not None:
                    r["record_hex"] = blob.hex()
                yield r
    for at in ("str", None, [1], {"a": 1}, True, 1.7e9, 10 ** 20, float("inf")):
        blob = json.dumps({key: {"at": at}, "c:\\other": "notadict"}).encode()
        for since in (0.0, 1.7e9):
            yield {"op": "last_sighting", "record": R, "folder": f, "since": since, "record_hex": blob.hex()}
        yield {"op": "last_sighting", "record": R, "folder": "c:\\other", "since": 0.0, "record_hex": blob.hex()}
    s0 = sight[0]
    yield {"op": "remember", "record": R, "folder": f, "sighting": s0, "now": 1.0, "record_dir": True}
    yield {"op": "remember", "record": R, "folder": f, "sighting": s0, "now": 1.0, "record_hidden": True,
           "record_hex": b"{}".hex()}
    yield {"op": "remember", "record": str(base / "rec" / "afile" / "sightings.json"), "folder": f,
           "sighting": s0, "now": 1.0}
    (base / "rec").mkdir(parents=True, exist_ok=True)
    (base / "rec" / "afile2").write_text("x")
    yield {"op": "remember", "record": str(base / "rec" / "afile2" / "sightings.json"), "folder": f,
           "sighting": s0, "now": 1.0}
    # settle over remembered records
    recs = []
    try:
        recs += [json.dumps(v) for v in json.loads(real).values()]
    except Exception:
        pass
    recs += [json.dumps(x) for x in [
        {"ours": ["dxgi.dll", "host64\\renodx-dlss5.addon64", "D3D12Core.dll", 5, None],
         "elsewhere": [SYS32 + "\\dxgi.dll", WOW + "\\D3D12Core.dll", "D:\\x\\D3D12Core.dll", 7,
                       SYS32 + "\\d3d9.dll", "C:\\WINDOWS\\system32\\nvngx_dlss.dll"],
         "missing": ["DXGI.DLL", "nvngx_dlssnr.dll", "d3d9.dll", 3], "at": 1, "x": [1]},
        {"ours": "dxgi.dll", "elsewhere": None, "missing": {"a": 1}},
        {"at": 5}, {}, [1], "str", 5, None,
        {"missing": ["d3d12core.dll"], "elsewhere": ["C:\\Windows\\SysWOW64\\d3d12core.dll"]},
    ]]
    recs += ['{"ours": [], "at": NaN, "n": 1e400, "b": 123456789012345678901234567890}',
             '{"ours": ["a"], "ours": ["dxgi.dll"]}', "{bad", "\ufeff{}"]
    file_lists = [OURS[0], OURS[1], OURS[3], ["dxgi.dll", "D3D12/D3D12Core.dll", "bin/d3d9.dll",
                                              "nvngx_dlssnr.dll", "host64/renodx-dlss5.addon64"],
                  [], None, "dxgi.dll", ["readme.txt"], [5]]
    for rt in recs:
        for fl in file_lists:
            for e in (None, {"SystemRoot": "D:\\Win"}):
                r = {"op": "settle", "rec_text": rt, "files": fl}
                if e:
                    r["env"] = e
                yield r


# ----------------------------------------------------------------- loops

def loop_requests(base: Path, F: Path):
    f = str(F)
    R = str(base / "loop" / "sightings.json")
    game = [10, 1, "Game.exe", f + "\\Game.exe"]
    other = [50, 1, "x.exe", "C:\\x\\x.exe"]
    mods = {"10": [f + "\\Game.exe", [f + "\\dxgi.dll", SYS32 + "\\dxgi.dll", SYS32 + "\\d3d11.dll"], ""]}
    ours = ["dxgi.dll", "nvngx_dlssnr.dll", "D3D12/D3D12Core.dll"]
    scripts = {
        "at_once": [[game, other]],
        "late": [[other], [other], [other], [game, other]],
        "blink": [[other], [game], [other], [other], [other], [game], [game]],
        "never": [[other]],
        "empty": [],
        "flicker": [[game], [], [game], [], [game], [], [game]],
    }
    for sname, snaps in scripts.items():
        for every, settle in ((4.0, 8.0), (0.5, 0.0), (1.0, 2.5), (10.0, 3.0)):
            for jobs in ([[f, ours, "Game.exe"]],
                         [[f, ours, ""], ["C:\\Never\\There", ["dxgi.dll"], "n.exe"]],
                         [[f.lower(), None, None], [f, ours, "Game.exe"]]):
                yield {"op": "recorder_run", "record": R, "snaps": snaps, "modules": mods, "every": every,
                       "settle": settle, "jobs": jobs, "max_sleeps": 25}
    yield {"op": "recorder_run", "record": R, "snaps": scripts["at_once"], "modules": mods,
           "jobs": [[f, 5, ""]], "max_sleeps": 5}
    yield {"op": "recorder_run", "record": R, "snaps": scripts["at_once"], "modules": mods,
           "jobs": [[f, "dxgi.dll", ""]], "max_sleeps": 5}
    yield {"op": "recorder_run", "record": R, "snaps": scripts["at_once"], "modules": mods,
           "jobs": [[f, {"dxgi.dll": 1}, ""]], "max_sleeps": 5}
    yield {"op": "recorder_run", "record": R, "snaps": scripts["at_once"], "modules": mods,
           "jobs": [], "max_sleeps": 5}
    # remember fails inside the loop (41 records, one not a dict): swallowed, retried
    bad = {f"c:\\g{i}": {"at": i} for i in range(40)}
    bad["c:\\x"] = "no"
    yield {"op": "recorder_run", "record": R, "snaps": scripts["at_once"], "modules": mods, "every": 4.0,
           "settle": 1.0, "jobs": [[f, ours, ""]], "max_sleeps": 12, "record_hex": json.dumps(bad).encode().hex()}
    yield {"op": "recorder_run", "record": R, "snaps": scripts["at_once"], "modules": mods, "every": 4.0,
           "settle": 1.0, "jobs": [[f, ours, ""]], "max_sleeps": 6, "record_dir": True}
    for sname, snaps in scripts.items():
        for ticks in (None, [], [True], [None, None, False], [False], [0, 0, 0, False], [True] * 3 + [False]):
            for seconds, settle in ((300.0, 6.0), (5.0, 2.0), (0.5, 0.0), (3.0, 1.25)):
                r = {"op": "wait_for", "snaps": snaps, "modules": mods, "folder": f, "ours": ours,
                     "exe": "Game.exe", "seconds": seconds, "settle": settle}
                if ticks is not None:
                    r["ticks"] = ticks
                yield r
    for o in (None, [], 5, "dxgi.dll"):
        yield {"op": "wait_for", "snaps": scripts["at_once"], "modules": mods, "folder": f, "ours": o,
               "exe": "", "seconds": 2.0, "settle": 1.0}


def requests(base: Path, games: list[Path]):
    F = fixture_game(base)
    yield from live_requests()
    yield from interp_requests(base, F)
    yield from records_requests(base, F)
    yield from loop_requests(base, F)
    yield from snapshot_requests()
    yield from game_requests(games)


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
def _at(v):
    """watch-at: a record's "at" when it is a number, else 0."""
    a = v.get("at", 0) if isinstance(v, dict) else 0
    return a if isinstance(a, (int, float)) else 0


def _remember_fixed(folder, s):
    """core/'s remember with the trim reading _at() (no AttributeError /
    TypeError on a hand-edited record past 40 sightings)."""
    rec = watch._load_records()
    key = os.path.normcase(str(Path(folder)))
    rec[key] = {
        "at": watch.time.time(), "exe": s.proc.path, "name": s.proc.name,
        "refused": s.loaded.refused, "modules": len(s.loaded.paths),
        "ours": sorted({os.path.basename(p) for p in s.ours}),
        "elsewhere": sorted(set(s.elsewhere))[:8], "missing": sorted(set(s.missing)),
    }
    if s.loaded.known:
        rec[key]["graphics"] = list(s.graphics)
    if len(rec) > watch._RECORD_KEEP:
        for k in sorted(rec, key=lambda k: _at(rec[k]))[:-watch._RECORD_KEEP]:
            rec.pop(k, None)
    try:
        watch.RECORD.parent.mkdir(parents=True, exist_ok=True)
        watch.RECORD.write_text(json.dumps(rec, indent=1), encoding="utf8")
    except OSError:
        pass


def _last_sighting_fixed(folder, since=0.0):
    got = watch._load_records().get(os.path.normcase(str(Path(folder))), {})
    if not isinstance(got, dict) or _at(got) < since - 60:
        return {}
    if "at" in got and not isinstance(got["at"], (int, float)):
        return {}                   # no time, no evidence
    return got


def py_fixed(req):
    if req.get("op") not in ("remember", "last_sighting", "recorder_run"):
        return None
    old = watch.remember, watch.last_sighting
    watch.remember, watch.last_sighting = _remember_fixed, _last_sighting_fixed
    try:
        return {"id": "watch-at", "ans": py_answer(req)}
    finally:
        watch.remember, watch.last_sighting = old


def FIXED(base):
    R = str(base / "fixw" / "sightings.json")
    f = "C:/g1"
    blob = json.dumps({os.path.normcase(str(Path(f))): {"at": "yesterday", "exe": "x"}}).encode()
    return [{"id": "watch-at", "req": {"op": "last_sighting", "record": R, "folder": f, "since": 1.7e9,
                                      "record_hex": blob.hex()},
             "py": {"err": "TypeError"}, "rs": {"ok": "{}"}},
            {"id": "watch-at", "req": {"op": "last_sighting", "record": R, "folder": f, "since": 0.0,
                                      "record_hex": blob.hex()},
             "py": {"err": "TypeError"}, "rs": {"ok": "{}"}}]
