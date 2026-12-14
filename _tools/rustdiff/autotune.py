r"""core/autotune.py against the port: reading the feeder's and the
OptiScaler forks' log lines, the work area out of the add-ons' configs, the
per-game history in settings.json, and the arithmetic and the sentences
built on it.

Fixture logs carry every line shape the two patterns accept (both
OptiScaler wordings, locale commas, Unicode digits and spaces) and the ones
they must not (truncated numbers, lower case, numbers too long for a float).
Floats JSON cannot carry travel as "nan"/"inf", ints past i64 as digits.
"""
from __future__ import annotations

import json
import math
import os
from pathlib import Path
from unittest import mock

from core import autotune as at
from core import prefs

from . import touch
from .prefs import listing, err


def _f(x):
    if x is None:
        return None
    x = float(x)
    if math.isnan(x):
        return "nan"
    if math.isinf(x):
        return "inf" if x > 0 else "-inf"
    return x


def _i(x):
    return x if -2 ** 63 <= x < 2 ** 63 else str(x)


def _fin(v):
    if v is None:
        return None
    if isinstance(v, str):
        return float(v)
    return float(v)


def _m_in(v):
    if v is None:
        return None
    return at.Measured(route=v.get("route", ""), resolution=v.get("resolution", 0),
                       fps=_fin(v.get("fps")), model_ms=_fin(v.get("model_ms")),
                       frames=v.get("frames", 0), source=v.get("source", ""),
                       from_config=v.get("from_config", True))


def _m_out(m):
    if m is None:
        return None
    return {"route": m.route, "resolution": m.resolution, "fps": _f(m.fps), "model_ms": _f(m.model_ms),
            "frames": _i(m.frames), "source": m.source, "from_config": m.from_config}


def _rows(req):
    if "rows_text" in req:
        v = json.loads(req["rows_text"])
        return v if isinstance(v, list) else []
    return req.get("rows") or []


def _hist_step(s):
    d = s.get("d", "")
    try:
        if s["do"] == "remember":
            with mock.patch.object(at.time, "time", lambda: s["now"]):
                return {"ok": at.remember(d, _m_in(s["m"]) or at.Measured("", 0))}
        if s["do"] == "history":
            return {"ok": json.dumps(at.history(d))}
        if s["do"] == "forget":
            return {"ok": at.forget(d)}
    except Exception as e:
        return err(e)
    return {"err": "unknown step"}


def _answer(req):
    op = req["op"]
    rows = _rows(req)
    latest = _m_in(req.get("latest"))
    if op == "measure":
        return _m_out(at.measure(req["feed"], req["opti"], req["route"], req["resolution"]))
    if op == "num":
        return _f(at._num(req["s"]))
    if op == "clamp":
        return at._clamp(_fin(req["r"]))
    if op == "config_name":
        return at.config_name(req["route"])
    if op == "written_after":
        return at.written_after(req["dir"], req["route"], req["log"])
    if op == "ran_at_exact":
        return at.ran_at_exact(req["dir"], req["route"])
    if op == "ran_at":
        return at.ran_at(req["dir"], req["route"], req["fallback"])
    if op == "points":
        return [[_i(a), _f(b)] for a, b in at._points(rows, req.get("route", ""))]
    if op == "solve":
        v = at._solve([(int(a), _fin(b)) for a, b in req["points"]])
        return None if v is None else [_f(v[0]), _f(v[1])]
    if op == "split":
        v = at.split(rows, latest)
        return None if v is None else [_f(v[0]), _f(v[1])]
    if op == "costs":
        cs = at.costs(rows, latest, tuple(req["areas"])) if "areas" in req else at.costs(rows, latest)
        return [{"resolution": c.resolution, "model_ms": _f(c.model_ms), "fps": _f(c.fps), "played": c.played}
                for c in cs]
    if op == "cost_lines":
        return at.cost_lines(rows, latest)
    if op == "shared":
        return {k: (_i(v) if isinstance(v, int) else _f(v)) for k, v in at.shared(rows, latest).items()}
    if op == "suggest":
        entry = json.loads(req["entry_text"]) if "entry_text" in req else None
        s = at.suggest(rows, _fin(req["target"]), req["current"], req["route"], latest, entry)
        return None if s is None else {"resolution": s.resolution, "lines": s.lines, "exact": s.exact}
    if op == "hist":
        side = Path(req["dir"]) / "py"
        side.mkdir(parents=True, exist_ok=True)
        f = side / "settings.json"
        if req.get("settings") is not None:
            f.write_bytes(bytes.fromhex(req["settings"]))
        saved = prefs.FILE
        prefs.FILE = f
        prefs._good.clear()
        try:
            steps = [_hist_step(s) for s in req["steps"]]
        finally:
            prefs.FILE = saved
            prefs._good.clear()
        return {"steps": steps, "files": listing(side)}
    raise KeyError(op)


def py_answer(req: dict):
    try:
        return {"ok": _answer(req)}
    except Exception as e:
        return err(e)


# ------------------------------------------------------------- fixtures

BIG = "9" * 400

FEEDS = [
    "",
    "nothing here",
    "1200 frames: feed CPU 0.42 ms/frame, GPU 1.10 ms, 87.3 fps\n",
    "300 frames: feed CPU 0.50 ms/frame 30.0 fps\n600 frames: feed CPU 0.44 ms/frame 58.1 fps\n900 frames: feed CPU 0.43 ms/frame 61.5 fps\n",
    "1200 frames: feed CPU 0,42 ms/frame, 87,3 fps",
    "1200 frames: feed CPU 0.42 ms/frame, 1.2.3 fps",
    "1200 frames: feed CPU 0.42 ms/frame 80 fps\n1200 frames: feed CPU 0.42 ms/frame 1.2.3 fps",
    "1.2.3 frames: feed CPU 0.42 ms/frame 80 fps",
    "1200 frames: feed CPU 0.42 ms/frame\n87.3 fps",
    "\u0661\u0662\u0660\u0660 frames: feed CPU 0.42 ms/frame \u0668\u0667.\u0663 fps",
    f"{BIG} frames: feed CPU 0.42 ms/frame 60 fps",
    "100000000000000000000 frames: feed CPU 0.42 ms/frame 60 fps",
    "1200 frames: feed CPU 0.42 ms/frame 0 fps",
    f"1200 frames: feed CPU 0.42 ms/frame {BIG} fps",
    "1200 frames: feed CPU 0.42 ms/frame 12 frames 3.5 fps 99 fps",
    "x1200 frames: feed CPU . ms/frame ., fps",
    "1200 frames: feed CPU 1 ms/frame, 60. fps and .5 fps",
    "1200 frames: feed cpu 0.42 ms/frame 60 fps",
]

OPTIS = [
    "",
    "DLSS-NR cost: 7.41 ms total = 7.23 ms model\n",
    "DLSS-NR elapsed: 6.07 ms total, 5.91 ms model\nDLSS-NR elapsed: 6.5 ms total, 6.0 ms model\n",
    "DLSS-NR cost: 7.41 ms total\nDLSS-NR cost: 8 ms total\nDLSS-NR cost: 9 ms total = 2 ms model\n",
    "DLSS-NR cost:\u30007,41 ms total =\x1c7,23 ms model",
    "DLSS-NR cost: 1.2.3 ms total = 4.5.6 ms model\nDLSS-NR cost: 1.2.3 ms total\n",
    "dlss-nr cost: 7 ms total = 6 ms model",
    "DLSS-NR cost:7 ms total=6 ms model DLSS-NR elapsed:\t5 ms total ,4 ms model",
    "DLSS-NR cost: 7 ms total = ms model",
    f"DLSS-NR cost: {BIG} ms total = {BIG} ms model\nDLSS-NR cost: 3 ms total",
    "\n".join(f"DLSS-NR cost: {i * 0.37:.2f} ms total = {i * 0.31:.2f} ms model" for i in range(1, 2001)),
]

OPTI_INIS = ["[Section]\nWorkingScale=0.75\n", "WorkingScale = 0,5\r\n", "  workingscale=1.5", "Work\u0130ngScale=0.6",
             "WorkingScale=auto", f"WorkingScale={BIG}", "WorkingScale=0.001", "; WorkingScale=0.5\nWorkingScale=0.9",
             "a=1\rWorkingScale=0.8", "\ufeffWorkingScale=0.7", "WorkingScale=1.2.3", "WorkingScale=.5",
             "WorkingScale=0.125", "WorkingScale=0.745", "WORKINGSCALE=\u0660.\u0665", "x WorkingScale=0.5",
             "\n\n   \n  WorkingScale\t=\t0.33", "WorkingScale=0.5x", "WorkingScale=,5", "WorkingScale=-0.5"]
FEED_CFGS = ["work_resolution=75", "WORK_RESOLUTION = 62.5", "work_resolution=63.5", "work_resolution=200",
             "work_re\u017folution=50", "work_resolution=", "#work_resolution=50", "work_resolution=0,7",
             f"work_resolution={BIG}", "Wor\u212a_resolution=40"]


def make_dirs(base: Path):
    out = []
    for i, t in enumerate(OPTI_INIS):
        out.append(("optiscaler", str(touch(base / "cfg" / f"o{i}" / "OptiScaler.ini", t).parent)))
    for i, t in enumerate(FEED_CFGS):
        out.append(("renodx", str(touch(base / "cfg" / f"f{i}" / "dlss5-feed.cfg", t).parent)))
    d = base / "cfg" / "u16"
    touch(d / "OptiScaler.ini", "WorkingScale=0.5".encode("utf-16"))
    touch(d / "dlss5-feed.cfg", b"work_resolution=\xff80\nwork_resolution=70")
    out += [("optiscaler", str(d)), ("renodx", str(d))]
    d = base / "cfg" / "dirs"
    (d / "OptiScaler.ini").mkdir(parents=True, exist_ok=True)
    (d / "dlss5-feed.cfg").mkdir(parents=True, exist_ok=True)
    out += [("optiscaler", str(d)), ("renodx", str(d)), ("renodx", str(base / "cfg" / "missing"))]
    return out


def written_dirs(base: Path):
    t = 1_700_000_000
    out = []
    for name, cfg_dt in (("later", 61), ("grace", 60), ("near", 59.9), ("before", -100), ("nolog", None)):
        d = base / "wa" / name
        for cfgname in ("OptiScaler.ini", "dlss5-feed.cfg"):
            p = touch(d / cfgname, "x")
            os.utime(p, (t + (cfg_dt or 0), t + (cfg_dt or 0)))
        log = d / "log.txt"
        if cfg_dt is not None:
            touch(log, "log")
            os.utime(log, (t, t))
        out.append((str(d), str(log)))
    out.append((str(base / "wa" / "nocfg"), out[0][1]))
    return out


ROWS = [
    [],
    [{"resolution": 75, "fps": 60.0, "route": "renodx"}],
    [{"resolution": 50, "fps": 90.0, "route": "renodx"}, {"resolution": 100, "fps": 60.0, "route": "renodx"}],
    [{"resolution": 100, "fps": 60.0}, {"resolution": 50, "fps": 90.0}, {"resolution": 75, "fps": 70.0}],
    [{"resolution": 73, "fps": 60.0}, {"resolution": 75, "fps": 59.0}],
    [{"resolution": 50, "fps": 60.0}, {"resolution": 100, "fps": 90.0}],
    [{"resolution": 50, "fps": 200.0, "route": "optiscaler"}, {"resolution": 100, "fps": 30.0, "route": "renodx"},
     {"resolution": 60, "fps": 80.0, "route": None}, {"resolution": 90, "fps": 50.0, "route": ""}],
    [{"resolution": "75", "fps": "60"}, {"resolution": "x", "fps": 60}, {"resolution": None, "fps": 60},
     {"resolution": 75.9, "fps": 50}, {"resolution": True, "fps": 40}, {"resolution": 40, "fps": "inf"},
     {"resolution": 45, "fps": 0}, {"resolution": 46, "fps": -5}, {"resolution": 47, "fps": None},
     {"resolution": 48, "fps": "1_0"}, {"resolution": 49, "fps": []}, {"fps": 60}, {"resolution": 50},
     "row", 5, None, [1, 2], {"resolution": 0, "fps": 60}, {"resolution": 100, "fps": "  70.5 "}],
    [{"resolution": 50, "fps": 1e-320}, {"resolution": 100, "fps": 1e-320}],
    [{"resolution": 50, "fps": 120.0}, {"resolution": 100, "fps": 119.99}],
    [{"resolution": 25, "fps": 300.0}, {"resolution": 100, "fps": 20.0}],
    [{"resolution": 50, "fps": 70.0, "route": "renodx"}, {"resolution": 100, "fps": 40.0, "route": "renodx"},
     {"resolution": 50, "fps": 75.0, "route": "renodx"}],
]
ROWS_TEXT = [
    '[{"resolution": Infinity, "fps": 60}]',
    '[{"resolution": NaN, "fps": 60}, {"resolution": 50, "fps": NaN}, {"resolution": 100, "fps": 60}]',
    '[{"resolution": 50, "fps": 123456789012345678901234567890}]',
    '[{"resolution": 1' + "0" * 400 + ', "fps": 60}]',
    '[{"resolution": 1' + "0" * 200 + ', "fps": 60}, {"resolution": 50, "fps": 60}]',
    '[{"resolution": 1' + "0" * 20 + ', "fps": 60}, {"resolution": 50, "fps": 90}]',
    '[{"resolution": 50, "fps": 90}, {"resolution": 100, "fps": 60}, {"resolution": "1e400", "fps": 1}]',
    '[{"resolution": 50, "fps": "nan"}, {"resolution": 100, "fps": "-inf"}, {"resolution": 75, "fps": "Infinity"}]',
]


def M(route="renodx", res=75, fps=None, model=None, frames=1200, source="the feed's frame-rate line", fc=True):
    return {"route": route, "resolution": res, "fps": fps, "model_ms": model, "frames": frames,
            "source": source, "from_config": fc}


LATEST = [
    None,
    M(fps=60.0), M(fps=60.0, res=50), M(fps=60.0, res=100), M(fps=144.0), M(fps=30.0, fc=False),
    M(fps=0.0, model=7.2, route="optiscaler", frames=900, source="the model's own cost lines"),
    M(model=7.2, route="optiscaler", frames=1), M(model=2.0, route="optiscaler", res=50), M(model=40.0, res=100),
    M(fps="nan"), M(model=-3.0), M(model="nan"), M(fps=60.0, res=0), M(model=7.0, res=0), M(fps=60.0, res=130),
    M(fps=60.0, frames=0), M(fps="inf"), M(model=7.2, fc=False), M(fps=59.0, route="optiscaler"),
]


def _entry(row, route="renodx"):
    return json.dumps({"name": "x", "measured": {route: row}})


ENTRIES = [
    _entry({"n": 4, "res": 50, "fps": 90.0}), _entry({"n": 3, "res": 100, "fps": 40}),
    _entry({"n": 2, "res": 50, "fps": 90.0}), _entry({"n": 3, "res": 75, "fps": 61.0}),
    _entry({"n": 5, "res": 74, "fps": 61.0}), _entry({"n": 9, "res": 25, "fps": 400.0}),
    _entry({"n": 3, "res": 50, "fps": 30.0}), _entry({"n": 3, "res": 25, "fps": 50.5}),
    _entry({"n": 3, "res": 50, "fps": 90.0}, "optiscaler"), _entry({"n": 3, "res": 50, "fps": 90.0}, "feeder"),
    _entry({"n": 3, "res": 50, "ms": 6.1}), _entry({"n": 3, "res": 50}),
    _entry({"n": True, "res": 50, "fps": 90.0}), _entry({"n": 3.0, "res": 50, "fps": 90.0}),
    _entry({"n": "3", "res": 50, "fps": 90.0}), _entry({"n": 3, "res": "50", "fps": 90.0}),
    _entry({"n": 3, "res": 50.0, "fps": 90.0}), _entry({"n": 3, "res": True, "fps": 90.0}),
    _entry({"n": 3, "res": 0, "fps": 90.0}), _entry({"n": 3, "res": 101, "fps": 90.0}),
    _entry({"n": 3, "res": 50, "fps": 0}), _entry({"n": 3, "res": 50, "fps": -5.0}),
    _entry({"n": 3, "res": 50, "fps": True}), _entry({"n": 3, "res": 50, "fps": "90"}),
    _entry({"n": 3, "res": 50, "fps": 5e-324}), _entry({"n": 3, "res": 50, "fps": 1e-300}),
    _entry({"n": 3, "res": 50, "fps": None}), _entry("row"), _entry([1, 2]),
    '{"measured": {"renodx": {"n": 3, "res": 50, "fps": NaN}}}',
    '{"measured": {"renodx": {"n": 3, "res": 50, "fps": Infinity}}}',
    '{"measured": {"renodx": {"n": 3, "res": 50, "fps": 1e400}}}',
    '{"measured": {"renodx": {"n": 3, "res": 50, "fps": ' + "9" * 400 + '}}}',
    '{"measured": {"renodx": {"n": ' + "9" * 40 + ', "res": 50, "fps": 90.0}}}',
    '{"measured": {"renodx": {"n": 3, "res": ' + "9" * 40 + ', "fps": 90.0}}}',
    '{"measured": {"renodx": {"n": 3, "res": 50, "fps": 90.0}, "renodx": {"n": 1, "res": 50, "fps": 90.0}}}',
    '{"measured": [1]}', '{"measured": null}', '{}', '[]', 'null', '"x"', '{"measured": {"": {"n": 3}}}',
]


def requests(base: Path, games: list[Path]):
    for feed in FEEDS:
        for opti in OPTIS:
            for route in ("optiscaler", "renodx", "", "OptiScaler"):
                if route != "optiscaler" and opti != OPTIS[0]:
                    continue
                if route == "optiscaler" and feed != FEEDS[0]:
                    continue
                yield {"op": "measure", "feed": feed, "opti": opti, "route": route, "resolution": 75}
        yield {"op": "measure", "feed": feed, "opti": feed, "route": "optiscaler", "resolution": 50}
    for opti in OPTIS:
        yield {"op": "measure", "feed": opti, "opti": opti, "route": "renodx", "resolution": 0}
    for s in ("", " 1 ", "0,75", "1.2.3", ".", "5.", ".5", ",", "1,2,3", "\u0663", "1_0", "abc", BIG, "-1", "inf"):
        yield {"op": "num", "s": s}
    for r in (0, 24.4, 25.5, 26.5, 62.5, 63.5, 99.5, 100.5, 1e300, -1e300, "nan", "inf", "-inf", -0.0, 74.49999999999999):
        yield {"op": "clamp", "r": r}
    for route in ("optiscaler", "renodx", "", "OPTISCALER"):
        yield {"op": "config_name", "route": route}
    for route, d in make_dirs(base):
        for rt in (route, "optiscaler" if route != "optiscaler" else "renodx"):
            yield {"op": "ran_at_exact", "dir": d, "route": rt}
            yield {"op": "ran_at", "dir": d, "route": rt, "fallback": 66}
    for d, log in written_dirs(base):
        for route in ("optiscaler", "renodx"):
            yield {"op": "written_after", "dir": d, "route": route, "log": log}
    yield {"op": "written_after", "dir": "", "route": "renodx", "log": ""}

    rowsets = [{"rows": r} for r in ROWS] + [{"rows_text": t} for t in ROWS_TEXT]
    for rs in rowsets:
        for route in ("", "renodx", "optiscaler"):
            yield dict(rs, op="points", route=route)
    for pts in ([], [[50, 10.0]], [[50, 11.1], [100, 16.7]], [[73, 16.7], [75, 16.9]], [[50, 16.7], [100, 11.1]],
                [[50, 10.0], [100, 10.02]], [[25, 3.3], [100, 50.0]], [[50, "inf"], [100, "inf"]],
                [[50, "nan"], [100, 10.0]], [[100, 16.7], [60, 12.0], [50, 11.1]], [[-50, 10.0], [100, 20.0]]):
        yield {"op": "solve", "points": pts}
    for rs in rowsets:
        for lt in LATEST:
            for op in ("split", "costs", "cost_lines", "shared"):
                yield dict(rs, op=op, latest=lt)
            for target in (60, 144.0, 30, 59.0, 0, -60, "nan"):
                for current in (75, 100, 25):
                    yield dict(rs, op="suggest", latest=lt, target=target, current=current, route="renodx")
    # the shared list's measured row for this game as the second point
    for et in ENTRIES:
        for rs in ({"rows": ROWS[0]}, {"rows": ROWS[1]}, {"rows": ROWS[2]}, {"rows": ROWS[4]},
                   {"rows": ROWS[6]}, {"rows_text": ROWS_TEXT[1]}):
            for lt in (LATEST[1], LATEST[2], LATEST[3], LATEST[4], LATEST[5], LATEST[6], LATEST[16]):
                for target, current in ((60, 75), (144.0, 100), (30, 25), (-60, 75)):
                    yield dict(rs, op="suggest", latest=lt, target=target, current=current,
                               route="renodx", entry_text=et)
    for areas in ([], [10, 200, 75], [50, 50]):
        yield {"op": "costs", "rows": ROWS[2], "latest": LATEST[1], "areas": areas}

    # the history in settings.json
    n = [0]

    def hist(settings, steps):
        n[0] += 1
        raw = None if settings is None else (settings if isinstance(settings, str) else json.dumps(settings))
        return {"op": "hist", "dir": str(base / f"h{n[0]:04d}"),
                "settings": None if raw is None else raw.encode("utf-8").hex(), "steps": steps}

    G = "C:\\Games\\Game"
    m1 = M(fps=60.0)
    m2 = M(fps=None, model=7.2, route="optiscaler")
    m3 = M(fps=70.0)
    m4 = M(fps=80.0, res=50)
    t = 1_700_000_000.7
    basic = [{"do": "history", "d": G}, {"do": "remember", "d": G, "m": m1, "now": t},
             {"do": "remember", "d": G.upper(), "m": m2, "now": t + 1}, {"do": "history", "d": G.lower()},
             {"do": "remember", "d": G, "m": m3, "now": t + 2}, {"do": "remember", "d": G, "m": m4, "now": t + 3},
             {"do": "history", "d": G}, {"do": "forget", "d": "c:\\games\\GAME"}, {"do": "history", "d": G},
             {"do": "forget", "d": G}]
    yield hist(None, basic)
    yield hist({}, [{"do": "remember", "d": G, "m": M(fps=50.0 + i, res=25 + i), "now": t + i} for i in range(12)]
               + [{"do": "history", "d": G}])
    yield hist({}, [{"do": "remember", "d": f"C:\\G{i}", "m": m1, "now": t + (i * 7919) % 100} for i in range(63)])
    junk = {f"c:\\g{i}": [{"at": i}] for i in range(60)}
    for extra in ([{"at": 1.5}, {"at": True}, {"at": "9"}, {"at": None}, "x"], [{"at": 1e400}], [{"at": float("nan")}],
                  [{"at": 10 ** 30}], "notalist", 5, None, [{"at": -1}]):
        j = dict(junk)
        j["c:\\junk"] = extra
        s = json.dumps({"autotune": j}).replace("1e+400", "Infinity")
        yield hist(s, [{"do": "remember", "d": "C:\\New", "m": m1, "now": t}, {"do": "history", "d": "c:\\junk"}])
    for value in ('"ab"', '5', '[1]', '[["c:\\\\games\\\\game", [{"resolution": 75, "fps": 1}]], ["ab"]]',
                  '[["k", 1], [1, 2], [true, 3], [1.0, 4], [null, 5], ["c:\\\\games\\\\game", []]]',
                  '[["abc"]]', '[[[1], 2]]', '"x"', '0', 'true', 'null', '[]', '{"c:\\\\games\\\\game": "notalist"}',
                  '{"c:\\\\games\\\\game": 5}', '{"c:\\\\games\\\\game": {"a": 1}}', '{"c:\\\\games\\\\game": null}',
                  '{"c:\\\\games\\\\game": [1, "x", {"resolution": 75, "route": "renodx"}, {"resolution": 75.0},'
                  ' {"resolution": 75, "route": null}, {"resolution": 75, "route": "optiscaler"}, {"resolution": "75"}]}'):
        s = '{"autotune": %s}' % value
        yield hist(s, [{"do": "history", "d": G}, {"do": "remember", "d": G, "m": m1, "now": t},
                       {"do": "history", "d": G}])
        yield hist(s, [{"do": "forget", "d": G}])
    yield hist("{bad", basic)
    yield hist(None, [{"do": "remember", "d": "C:\\Games\\\u00d6L\u00dcM \u0130", "m": m1, "now": t},
                      {"do": "history", "d": "c:\\games\\\u00f6l\u00fcm i\u0307"}])

    # this machine's game folders
    for g in games:
        for route in ("optiscaler", "renodx"):
            yield {"op": "ran_at_exact", "dir": str(g), "route": route}
            for log in ("ReShade.log", "OptiScaler.log", "dlss5-feed.log"):
                yield {"op": "written_after", "dir": str(g), "route": route, "log": str(g / log)}
        for log in ("dlss5-feed.log", "OptiScaler.log", "ReShade.log"):
            p = g / log
            try:
                if p.is_file() and p.stat().st_size < 20_000_000:
                    txt = p.read_text(encoding="utf8", errors="replace")
                    yield {"op": "measure", "feed": txt, "opti": txt, "route": "renodx", "resolution": 75}
                    yield {"op": "measure", "feed": txt, "opti": txt, "route": "optiscaler", "resolution": 75}
            except OSError:
                pass


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
_orig = {n: getattr(at, n) for n in ("_num", "_points", "history", "remember", "forget",
                                     "suggest", "ran_at_exact")}


def _num_fixed(s):
    v = _orig["_num"](s)
    return v if v is None or math.isfinite(v) else None


def _ran_at_exact_fixed(install_dir, route):
    try:
        return _orig["ran_at_exact"](install_dir, route)
    except OverflowError:
        return None


def _hist_all():
    v = prefs.get(at.HISTORY_KEY)
    return dict(v) if isinstance(v, dict) else {}


def _history_fixed(install_dir):
    rows = _hist_all().get(at._key(install_dir))
    return [r for r in (rows if isinstance(rows, list) else []) if isinstance(r, dict)]


def _remember_fixed(install_dir, m):
    all_ = _hist_all()
    rows = [r for r in (all_.get(at._key(install_dir)) or [])
            if isinstance(r, dict)
            and not (r.get("resolution") == m.resolution
                     and (r.get("route") or m.route) == m.route)]
    rows.append({"resolution": m.resolution, "fps": m.fps, "model_ms": m.model_ms,
                 "route": m.route, "at": int(at.time.time())})
    all_[at._key(install_dir)] = rows[-at.MAX_SAMPLES:]
    if len(all_) > at.MAX_GAMES:
        def newest(item):
            seen = [int(r["at"]) for r in (item[1] if isinstance(item[1], list) else [])
                    if isinstance(r, dict) and isinstance(r.get("at"), (int, float))
                    and not isinstance(r.get("at"), bool) and math.isfinite(r["at"])]
            return max(seen, default=0)
        all_ = dict(sorted(all_.items(), key=newest)[-at.MAX_GAMES:])
    prefs.set_(at.HISTORY_KEY, all_)


def _forget_fixed(install_dir):
    all_ = _hist_all()
    if all_.pop(at._key(install_dir), None) is not None:
        prefs.set_(at.HISTORY_KEY, all_)


def _points_fixed(rows, route=""):
    out = {}
    for r in rows:
        if not isinstance(r, dict):
            continue
        if route and (r.get("route") or route) != route:
            continue
        try:
            res, fps = int(r["resolution"]), float(r["fps"])
        except (KeyError, TypeError, ValueError, OverflowError):
            continue
        if not math.isfinite(fps):
            continue
        if res and fps > 0:
            out[res] = 1000.0 / fps
    return sorted(out.items())


def _suggest_fixed(rows, target_fps, current, route, latest=None, entry=None):
    num = isinstance(target_fps, (int, float))
    if target_fps and latest and num and not (target_fps > 0 and math.isfinite(target_fps)):
        return None
    mm = latest.model_ms if latest else None
    if target_fps and latest and not latest.fps and mm and not (mm > 0 and math.isfinite(mm)):
        return None
    return _orig["suggest"](rows, target_fps, current, route, latest, entry)


_TWIN = {"_num": _num_fixed, "_points": _points_fixed, "history": _history_fixed,
         "remember": _remember_fixed, "forget": _forget_fixed, "suggest": _suggest_fixed,
         "ran_at_exact": _ran_at_exact_fixed}
_IDS = {"num": "autotune-inf", "measure": "autotune-inf", "ran_at_exact": "autotune-inf",
        "ran_at": "autotune-inf", "points": "autotune-inf", "split": "autotune-inf",
        "costs": "autotune-inf", "cost_lines": "autotune-inf", "shared": "autotune-inf",
        "suggest": "autotune-suggest", "hist": "autotune-dict"}


def py_fixed(req):
    fid = _IDS.get(req.get("op"))
    if fid is None:
        return None
    for n, f in _TWIN.items():
        setattr(at, n, f)
    try:
        return {"id": fid, "ans": py_answer(req)}
    finally:
        for n, f in _orig.items():
            setattr(at, n, f)


def FIXED(base):
    lat = {"route": "optiscaler", "resolution": 75, "model_ms": 6.0, "frames": 10, "source": "x"}
    hist = {"op": "hist", "dir": str(base / "fixh"), "settings": b'{"autotune": "abc"}'.hex(),
            "steps": [{"do": "history", "d": "C:/g"}]}
    files = [["settings.json", b'{"autotune": "abc"}'.hex()]]
    return [
        {"id": "autotune-suggest", "req": {"op": "suggest", "rows": [], "latest": lat, "target": -60,
                                          "current": 75, "route": "optiscaler"},
         "py": {"err": "TypeError"}, "rs": {"ok": None}},
        {"id": "autotune-inf", "req": {"op": "num", "s": "9" * 400},
         "py": {"ok": "inf"}, "rs": {"ok": None}},
        {"id": "autotune-dict", "req": hist,
         "py": {"ok": {"steps": [{"err": "AttributeError"}], "files": files}},
         "rs": {"ok": {"steps": [{"ok": "[]"}], "files": files}}},
    ]
