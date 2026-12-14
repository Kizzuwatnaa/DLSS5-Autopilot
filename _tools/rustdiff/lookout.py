r"""core/lookout.py against the port: set_games over every record shape,
and the run loop over scripted process tables (one snapshot per poll), a
clock that moves only when the loop waits, and a stop event that sets
itself after req["waits"] waits. Events, waits, the running table, the
sightings file and the log are compared; start/stop/alive on real threads
with nothing to watch. Nothing real is read but the fixture folders.
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

from core import log, lookout, watch

from . import make_pe, touch
from . import watch as W
from .games import game_of
from .net import setup


class _Stop:
    def __init__(self, n, fake):
        self.left, self.fake, self.waits = n, fake, []

    def is_set(self):
        return self.left <= 0

    def wait(self, t):
        self.waits.append(float(t))
        self.fake.clock += t
        self.fake.wall += t
        self.left -= 1

    def __bool__(self):
        return True


def _ev(e):
    kind, folder, x = e
    if kind == "started":
        return [kind, str(folder), W._sj(x) if x is not None else None]
    return [kind, str(folder), float(x)]


def _record(req) -> Path:
    p = Path(req["record"])
    if p.is_file():
        p.unlink()
    p.parent.mkdir(parents=True, exist_ok=True)
    if req.get("record_hex") is not None:
        p.write_bytes(bytes.fromhex(req["record_hex"]))
    return p


def py_answer(req: dict):
    setup(req)
    logged = []
    saved = (log.write, log.exception, lookout.time)
    log.write = lambda text, level="info": logged.append([level, text])
    log.exception = lambda where, exc=None: logged.append(
        ["ERROR", f"{where}\n{type(exc or sys.exc_info()[1]).__name__}"])
    fake = W.Fake(req)
    record = _record(req)
    events = []
    raise_on = req.get("raise_on") or []

    def on_event(e):
        events.append(_ev(e))
        if len(events) - 1 in raise_on:
            raise RuntimeError("the window is gone")

    try:
        with W.patched(fake, record):
            lookout.time = W._Clock(fake)
            lk = lookout.Lookout(on_event, req.get("poll", lookout.POLL), req.get("settle", lookout.SETTLE))
            n = lk.set_games([game_of(g) for g in req.get("games") or []])
            jobs = [[k, str(j["folder"]), j["ours"], j["exe"]] for k, j in lk._folders.items()]
            op = req["op"]
            if op == "set_games":
                out = {"n": n, "count": lk.count(), "jobs": jobs}
            elif op == "run":
                stop = _Stop(req.get("waits", 10), fake)
                lk._run(stop)
                out = {"n": n, "jobs": jobs, "events": events, "waits": stop.waits,
                       "running": [[k, r["since"], r["read"], r["exe"]] for k, r in lk.running.items()],
                       "record": record.read_bytes().decode("utf8", "replace") if record.is_file() else None}
            elif op == "threads":
                seen = [lk.alive]
                lk.start()
                seen.append(lk.alive)
                lk.start()
                seen.append(lk.alive)
                lk.stop()
                seen.append(lk.alive)
                lk.start()
                seen.append(lk.alive)
                lk.stop()
                seen.append(lk.alive)
                out = seen
            else:
                raise KeyError(op)
        res = {"ok": out}
    except Exception as e:
        res = {"err": type(e).__name__}
    finally:
        log.write, log.exception, lookout.time = saved
    res["log"] = logged
    return res


def requests(base: Path, games: list[Path]):
    n = 0

    def d():
        nonlocal n
        n += 1
        return base / f"r{n}"

    gd = base / "games"
    rec = {"tool": "dlss5-autopilot", "path": "renodx", "complete": True, "exe": "Game.exe",
           "files": ["dxgi.dll", "renodx-dlss5.addon64", "ReShade.ini"]}
    shapes = {
        "good": json.dumps(rec),
        "files-str": json.dumps({**rec, "files": "ab"}),
        "files-int": json.dumps({**rec, "files": 5}),
        "files-none": json.dumps({**rec, "files": None}),
        "files-mixed": json.dumps({**rec, "files": ["dxgi.dll", 5, None, ["x"], "sub/x.dll"]}),
        "exe-int": json.dumps({**rec, "exe": 5}),
        "exe-none": json.dumps({**rec, "exe": None}),
        "no-exe": json.dumps({k: v for k, v in rec.items() if k != "exe"}),
        "list": "[1, 2]",
        "null": "null",
        "empty": "{}",
        "broken": "{nope",
        "rolled": json.dumps({"notes": ["rolled back: nothing of this install was left in the folder"]}),
    }
    folders = {}
    for name, text in shapes.items():
        f = gd / name
        make_pe(f / "Game.exe", imports=["d3d11.dll", "dxgi.dll", "kernel32.dll", "user32.dll"])
        touch(f / "dxgi.dll", b"MZ")
        touch(f / "dlss5-autopilot.json", text)
        folders[name] = f
    bare = gd / "bare"
    make_pe(bare / "Game.exe", imports=["d3d11.dll"])
    sub = gd / "sub"
    make_pe(sub / "bin" / "Game.exe", imports=["d3d11.dll", "dxgi.dll"])
    touch(sub / "bin" / "dlss5-autopilot.json", json.dumps(rec))
    touch(sub / "bin" / "dxgi.dll", b"MZ")

    def G(f, exe="Game.exe", **kw):
        g = {"name": f.name, "folder": str(f)}
        if exe is not None:
            g["exe"] = str(f / exe)
        g.update(kw)
        return g

    allg = [G(f) for f in folders.values()] + [G(bare), G(bare, exe=None), G(sub, exe="bin/Game.exe"),
                                              G(folders["good"]), G(folders["good"], install_root=str(sub / "bin")),
                                              G(gd / "missing")]
    for g in allg:
        yield {"op": "set_games", "games": [g], "record": str(d() / "s.json")}
    yield {"op": "set_games", "games": allg, "record": str(d() / "s.json")}
    yield {"op": "set_games", "games": [], "record": str(d() / "s.json")}

    good = folders["good"]
    exe = str(good / "Game.exe")
    p_game = [100, 4, "Game.exe", exe]
    p_child = [101, 100, "crash.exe", str(good / "crash.exe")]
    p_other = [200, 4, "explorer.exe", r"C:\Windows\explorer.exe"]
    mods = {"100": [exe, [exe, str(good / "dxgi.dll"), r"C:\Windows\System32\d3d11.dll"], ""],
            "101": [str(good / "crash.exe"), [], ""]}
    mods_sys = {"100": [exe, [exe, r"C:\Windows\System32\dxgi.dll", r"C:\Windows\System32\d3d11.dll"], ""]}
    mods_ref = {"100": [exe, [], "access denied"]}
    up, down = [p_other, p_game, p_child], [p_other]
    many = json.dumps({f"k{i}": {"at": i} for i in range(41)} | {"bad": 5}).encode().hex()
    scripts = {
        "long": [down, up, up, up, up, up, up, up, up, up, down, down],
        "short": [down, up, up, down, down],
        "never": [down],
        "flap": [up, down, up, down, up, up, up, up, up, up, up, up, down],
        "always": [up],
        "empty": [],
        "twenty": [down] + [up] * 20 + [down, down],
        "nineteen": [down] + [up] * 19 + [down, down],
    }
    for sname, snaps in scripts.items():
        for poll, settle in ((4.0, 8.0), (0.5, 0.0), (10.0, 30.0), (1.0, 3.0)):
            for m in (mods, mods_sys, mods_ref, {}):
                yield {"op": "run", "games": [G(good)], "snaps": snaps, "modules": m, "poll": poll,
                       "settle": settle, "waits": 30, "record": str(d() / "s.json")}
    for ro in ([0], [1], [0, 1]):
        yield {"op": "run", "games": [G(good)], "snaps": scripts["long"], "modules": mods, "poll": 4.0,
               "settle": 8.0, "waits": 30, "raise_on": ro, "record": str(d() / "s.json")}
    for hx in (many, "", "7b7d", "5b5d", "ff"):
        yield {"op": "run", "games": [G(good)], "snaps": scripts["long"], "modules": mods, "poll": 4.0,
               "settle": 8.0, "waits": 20, "record": str(d() / "s.json"), "record_hex": hx}
    # two games at once, one through a subfolder
    sexe = str(sub / "bin" / "Game.exe")
    s_up = [300, 4, "Game.exe", sexe]
    yield {"op": "run", "games": allg, "snaps": [down, up + [s_up], up + [s_up], up, up, up, up, [s_up], [], []],
           "modules": {**mods, "300": [sexe, [sexe, str(sub / "bin" / "dxgi.dll")], ""]}, "poll": 4.0,
           "settle": 8.0, "waits": 20, "record": str(d() / "s.json")}
    yield {"op": "run", "games": [], "snaps": [up], "modules": mods, "waits": 3, "record": str(d() / "s.json")}
    yield {"op": "threads", "games": [], "record": str(d() / "s.json")}
    # this machine's games, read only: no record, nothing running
    for g in games[:19]:
        yield {"op": "set_games", "games": [{"name": g.name, "folder": str(g), "exe": str(g / "x.exe")}],
               "record": str(d() / "s.json")}
