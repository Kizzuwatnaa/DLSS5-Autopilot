r"""core/drivernote.py against the port: the notes over drivers x shared
lists (hostile ones too) x install records, the record builder over
manifests in every shape (legacy names, rolled back, wrong types, broken
JSON, games naming the folder), and the stateful check over a settings file
in the scratch folder. This machine's game folders go in as installs, read
only (manifest + the route detection walk).
"""
from __future__ import annotations

import json
import random
from pathlib import Path

from core import drivernote, prefs

from .games import game_of
from .net import setup

ROUTES = ["feeder", "standalone", "native", "bridge", "optiscaler", "renodx",
          "upstream", "uplift", "amd", "foveated", "zzz", ""]
DRIVERS = ["616.56", "616.64", "616.92", "617.14", "600.10", "abc",
           "616.64.1", " 616.70", "", "616.6"]


def py_answer(req: dict):
    d = setup(req)
    saved = prefs.FILE
    if d is not None:
        prefs.FILE = d / "settings.json"
    prefs._good.clear()
    try:
        data = json.loads(req["data"]) if isinstance(req.get("data"), str) else None
        games = [game_of(g) for g in req.get("games") or []]
        op = req["op"]
        if op == "notes":
            out = drivernote.driver_change_notes(req.get("old", ""), req.get("new", ""),
                                                 [dict(r) for r in req["installs"]], data)
        elif op == "installed":
            out = drivernote.installed(games, data, req.get("driver", ""))
        elif op == "check":
            notes = drivernote.check_driver_change(games, data, req.get("driver"))
            out = {"notes": notes, "pref": prefs.get(drivernote.PREF_KEY)}
        else:
            raise KeyError(op)
        return {"ok": out}
    except Exception as e:
        return {"err": type(e).__name__}
    finally:
        prefs.FILE = saved
        prefs._good.clear()


def _counts(rnd):
    w = rnd.choice([0, 1, 3, 4, 9, 40, 103, 200])
    f = rnd.choice([0, 2, 10, 14, 50, 94])
    return {"worked": w, "failed": f}


def _data(rnd):
    games = {}
    for exe in ("a.exe", "b.exe", "c.exe"):
        if rnd.random() < 0.8:
            games[exe] = {"routes": {r: _counts(rnd) for r in rnd.sample(ROUTES[:10], rnd.randint(0, 5))}}
    by_driver = {dv: {r: _counts(rnd) for r in rnd.sample(ROUTES[:10], rnd.randint(0, 4))}
                 for dv in rnd.sample(DRIVERS[:8], rnd.randint(0, 5))}
    by_class = {k: {r: _counts(rnd) for r in rnd.sample(ROUTES[:10], 3)}
                for k in ("DX11/none", "DX12/dlss")} if rnd.random() < 0.5 else {}
    out = {"games": games, "by_driver": by_driver}
    if by_class:
        out["by_class"] = by_class
    return out


def _record(rnd, i):
    return {"name": rnd.choice([f"Game {i}", "Ölü", "x"]),
            "exe": rnd.choice(["a.exe", "b.exe", "c.exe", "", "dir/a.exe", "A.EXE"]),
            "route": rnd.choice(ROUTES),
            "klass": rnd.choice(["DX11/none", "DX12/dlss", "", "VULKAN/none"]),
            "renodx": rnd.choice(["", "4.55", "4.70", "4.60", "5.2.1"]),
            "offer": rnd.choice([None, [], rnd.sample(ROUTES[:10], rnd.randint(1, 5))])}


HOSTILE = [None, "[]", "{}", '{"games": []}', '{"games": {"a.exe": 5}}',
           '{"by_driver": "x", "games": {}}', '{"by_driver": {"616.64": {"feeder": 7}}}',
           '{"games": {"a.exe": {"routes": {"feeder": {"worked": "3", "failed": 2.5}}}},'
           ' "by_driver": {"616.64": {"feeder": {"worked": 0, "failed": 12}}}}',
           '{"games": {"a.exe": {"routes": {"feeder": {"worked": true, "failed": -4}}}}}',
           '{"games": {"a.exe": {"routes": {"feeder": {"worked": 103, "failed": 94}}}},'
           ' "by_driver": {"616.64": {"feeder": {"worked": "x", "failed": 14}}}}']

BAD = ('{"games": {"a.exe": {"routes": {"feeder": {"worked": 103, "failed": 94},'
       ' "standalone": {"worked": 40, "failed": 10}, "native": {"worked": 2, "failed": 0}}}},'
       ' "by_driver": {"616.64": {"feeder": {"worked": 4, "failed": 14},'
       ' "standalone": {"worked": 1, "failed": 20}}, "616.92": {"feeder": {"worked": 0, "failed": 30}}}}')


def _manifest(rnd):
    m = {"exe": rnd.choice(["a.exe", "b.exe", "", 5, None, "ö.exe"]),
         "api": rnd.choice(["DX11", "DX12", "Vulkan", "", 3, None, "dx12 "]),
         "bitness": rnd.choice([64, 32, None, True, "64", 2 ** 40, -64]),
         "path": rnd.choice(["feeder", "standalone", "native", "optiscaler", "", None, 7]),
         "files": rnd.choice([["x"], [], None]),
         "native_dlss": rnd.choice([True, False, 1, "", None]),
         "upscaler": rnd.choice(["", "fsr", "xess", 1, None]),
         "components": rnd.choice([{"renodx": "4.70"}, {"renodx": "4.55"}, {"renodx": 4},
                                   {}, None, "x"])}
    if rnd.random() < 0.15:
        m["notes"] = ["rolled back: nothing of this install was left in the folder"]
    for k in list(m):
        if rnd.random() < 0.08:
            del m[k]
    return m


def requests(base: Path, games: list[Path]):
    rnd = random.Random(5)
    n = 0

    def d():
        nonlocal n
        n += 1
        return str(base / f"r{n}")

    # the notes, pure
    datasets = [BAD] + HOSTILE + [json.dumps(_data(rnd)) for _ in range(40)]
    for text in datasets:
        for _ in range(30):
            yield {"op": "notes", "old": rnd.choice(DRIVERS), "new": rnd.choice(DRIVERS),
                   "installs": [_record(rnd, i) for i in range(rnd.randint(0, 4))], "data": text}
    for old in DRIVERS:
        for new in DRIVERS:
            yield {"op": "notes", "old": old, "new": new, "data": BAD,
                   "installs": [{"name": "A", "exe": "a.exe", "route": "feeder", "klass": "DX11/none",
                                 "renodx": "4.70", "offer": ["feeder", "standalone", "native"]},
                                {"name": "B", "exe": "b.exe", "route": "standalone", "klass": "",
                                 "renodx": "", "offer": ["standalone", "feeder"]}]}

    # the record builder and the check, over folders
    for i in range(120):
        dirr = d()
        setup_ = []
        installs = []
        gl = []
        for j in range(rnd.randint(0, 4)):
            folder = f"g{j}"
            kind = rnd.random()
            if kind < 0.6:
                setup_.append({"path": f"{folder}/dlss5-autopilot.json", "text": json.dumps(_manifest(rnd))})
            elif kind < 0.7:
                setup_.append({"path": f"{folder}/dlss5-installer.json", "text": json.dumps(_manifest(rnd))})
            elif kind < 0.75:
                setup_.append({"path": f"{folder}/dlss5-autopilot.json", "text": rnd.choice(["[1]", "null", "{", "5"])})
            elif kind < 0.8:
                setup_.append({"path": f"{folder}/dlss5-autopilot.json", "hex": "ff fe 00 7b".replace(" ", "")})
            if rnd.random() < 0.3:
                setup_.append({"path": f"{folder}/nvngx_dlss.dll", "text": "x"})
            if rnd.random() < 0.2:
                setup_.append({"path": f"{folder}/libxess.dll", "text": "x"})
            setup_.append({"path": f"{folder}/keep", "text": ""})
            installs.append(str(Path(dirr) / folder))
            if rnd.random() < 0.5:
                gl.append({"name": rnd.choice([f"My Game {j}", "", "Çay"]),
                           "folder": str(Path(dirr) / folder),
                           "install_root": str(Path(dirr) / folder).upper() if rnd.random() < 0.3
                           else str(Path(dirr) / folder)})
        if rnd.random() < 0.2:
            installs.append(str(Path(dirr) / "missing"))
        settings = {"installs": installs}
        if rnd.random() < 0.6:
            settings["last_driver"] = rnd.choice(DRIVERS[:5] + [5, None])
        setup_.append({"path": "settings.json", "text": json.dumps(settings)})
        text = rnd.choice([BAD, BAD, None, "{}", '{"games": []}'] + [json.dumps(_data(rnd))])
        drv = rnd.choice(DRIVERS)
        yield {"op": "installed", "dir": dirr, "setup": setup_, "games": gl, "data": text, "driver": drv}
        yield {"op": "check", "dir": dirr, "setup": setup_, "games": gl, "data": text or BAD, "driver": drv}
    # the check twice in a row: recorded, then quiet
    dirr = d()
    st = [{"path": "settings.json", "text": json.dumps({"last_driver": "616.56", "installs": []})}]
    yield {"op": "check", "dir": dirr, "setup": st, "data": BAD, "driver": "616.64"}
    yield {"op": "check", "dir": d(), "setup": [], "data": BAD, "driver": "616.64"}
    yield {"op": "check", "dir": d(), "setup": st, "data": BAD}
    yield {"op": "check", "dir": d(), "setup": [{"path": "settings.json", "text": "{"}], "data": BAD, "driver": "616.92"}
    # no shared results to read (3.0 gate): the change is not recorded, so
    # its note is not lost; a first start still records
    for empty in ("{}", "[]", "0", '""', "5", '{"games": {}}'):
        yield {"op": "check", "dir": d(), "setup": st, "data": empty, "driver": "616.64"}
        yield {"op": "check", "dir": d(), "setup": [], "data": empty, "driver": "616.64"}

    # this machine's game folders as installs, read only
    real = [str(g) for g in games[:40]]
    if real:
        for drv in ("616.64", "616.92"):
            dirr = d()
            yield {"op": "installed", "dir": dirr, "driver": drv, "data": BAD,
                   "setup": [{"path": "settings.json", "text": json.dumps({"installs": real})}]}
