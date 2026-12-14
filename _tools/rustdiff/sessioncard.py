r"""core/sessioncard.py against the port: the stat line, the state and the
whole card, over every verdict stage, every Measured shape (real ones and
attributes of the wrong JSON type), and results that are not dicts.
"""
from __future__ import annotations

import itertools
from pathlib import Path
from types import SimpleNamespace

from core import sessioncard, verdicts


def _measured(m):
    return SimpleNamespace(**m) if isinstance(m, dict) else m


def py_answer(req: dict):
    op = req["op"]
    try:
        if op == "stat_line":
            return {"ok": sessioncard.stat_line(_measured(req.get("m")))}
        if op == "state_of":
            return {"ok": sessioncard.state_of(req.get("result"))}
        if op == "build":
            return {"ok": sessioncard.build(req.get("result"), req.get("entry"),
                                            _measured(req.get("measured")),
                                            req.get("running", ""))}
    except Exception as e:      # an uncaught exception is an answer too
        return {"err": type(e).__name__}
    return {"err": f"unknown op {op}"}


VALUES = [None, 0, 1, 2.5, 0.05, 0.5, 1.5, 59.94, 1e20, -3.25, 1e300, True, False,
          "", "60", " 75 ", "1_000", "1.5", "abc", "\u0661\u0662", "+7", "-0", [], [1], {},
          {"a": 1}, 1234567, 18446744073709551615, -9223372036854775808]


def measured_shapes():
    yield None
    yield 5
    yield "fps"
    yield [1, 2]
    yield {}
    real = [
        {"route": "feeder", "resolution": 75, "fps": 58.6, "model_ms": None, "frames": 12345},
        {"route": "opti", "resolution": 100, "fps": None, "model_ms": 3.14159, "frames": 0},
        {"route": "opti", "resolution": 50, "fps": 120.0, "model_ms": 2.05, "frames": 999,
         "from_config": False},
        {"resolution": 66.6, "fps": 44.5, "frames": 1000000, "from_config": True},
        {"fps": 0.0, "frames": 10},
        {"fps": 30},
        {"model_ms": 0, "resolution": 0},
    ]
    yield from real
    for key in ("model_ms", "fps", "resolution", "frames", "from_config"):
        for v in VALUES:
            m = {"fps": 60.0, "resolution": 75, "frames": 100}
            m[key] = v
            yield m
            if key != "model_ms":
                m2 = dict(m, model_ms=1.25)
                yield m2


def titles():
    out = [s for _n, _w, starts in verdicts.CHAIN for s in starts[:2]]
    out += list(verdicts._PERSON_SAID_FAILED)[:2]
    out += ["", "Something nobody maps", None, 0, 3, ["Working"], "Working"]
    return out


def requests(base: Path, games: list[Path]):
    shapes = list(measured_shapes())
    for m in shapes:
        yield {"op": "stat_line", "m": m}
    results = [None, 5, "x", [], {}, {"ok": True}, {"ok": 1, "title": "x"}]
    for t in titles():
        results.append({"ok": False, "title": t})
        results.append({"title": t})
    for r in results:
        yield {"op": "state_of", "result": r}
    entries = [None, {}, "x", {"next": "bridge", "why": "it crashed"}, {"next": "", "why": "w"},
               {"next": 0, "why": 1}, {"next": ["a"], "why": None}, {"next": 5}]
    findings = [None, [], ["a", "b"], "abc", {"k": 1, "j": 2}, 0, 7, True, [1, None, {"x": 1}],
                "\u00f6\U0001f600"]
    kinds = ["diagnosis", "other", None, 1, ["diagnosis"]]
    for t, e in itertools.product(titles(), entries):
        yield {"op": "build", "result": {"kind": "diagnosis", "title": t, "findings": ["f1"]},
               "entry": e, "measured": shapes[5]}
    for f, k in itertools.product(findings, kinds):
        yield {"op": "build", "result": {"kind": k, "title": "Working", "ok": True,
                                         "findings": f}, "entry": None, "measured": shapes[6]}
        yield {"op": "build", "result": {"kind": k, "title": "The install crashed",
                                         "findings": f}, "entry": entries[3], "measured": None}
    for m in shapes:
        yield {"op": "build", "result": {"kind": "diagnosis", "ok": True, "title": "Working",
                                         "findings": "x"}, "entry": {}, "measured": m}
    for r in results:
        yield {"op": "build", "result": r, "entry": None, "measured": None}
    for run in ("", "Cyberpunk 2077", "\u00d6l\u00fcm", 0, 1, 2.5, None, ["a"], {"x": None}, True):
        yield {"op": "build", "result": None, "entry": None, "measured": None, "running": run}
        yield {"op": "build", "result": {"kind": "diagnosis", "title": "Working", "ok": True},
               "entry": None, "measured": shapes[5], "running": run}
