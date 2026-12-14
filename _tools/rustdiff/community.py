r"""core/community.py against the port: parsing and counting the shared
results (#414: unknown is not failed), the per-game advice, the class and
driver tables, the Wilson bounds, rank_routes / next_route, the record and
its issue link - over the published list as recorded (docs/ and this
machine's cached copy, read only) and over hand-made and hostile lists.
fetch() and cached() run on the fake network of rustdiff.net, the cache in
the request's own scratch folder.

Every answer is json.dumps of the result, so big ints, NaN and Infinity
compare exactly; values go in as JSON text, json.loads'd on both sides.
"""
from __future__ import annotations

import json
import os
import urllib.parse
from pathlib import Path
from types import SimpleNamespace

from core import community, dlss, net, verdicts

from . import ROOT
from .net import run as net_run


def _j(req, k):
    t = req.get(k)
    return None if t is None else json.loads(t)


def _game(req):
    g = req.get("game")
    if g is None:
        return None
    return SimpleNamespace(exe=Path(g["exe"]) if g.get("exe") is not None else None,
                           name=g.get("name"), api=g.get("api"))


def _exe(req):
    e = req.get("exe")
    if e is None:
        return None
    return e if req.get("exe_kind") == "str" else Path(e)


def _answer(req):
    op = req["op"]
    C = community
    if op == "route_name":
        return C.route_name(req["route"])
    if op == "game_class":
        return C.game_class(req.get("api"), req.get("native", False), req.get("upscaler", ""))
    if op == "record":
        return C.record(_game(req), req.get("route", ""), _j(req, "result"), api=req.get("api", ""),
                        build=req.get("build", ""), gpu_sm=_j(req, "gpu_sm"), gpu_name=req.get("gpu_name", ""),
                        driver=req.get("driver", ""), version=req.get("version", ""),
                        measured=_j(req, "measured"), said_by=req.get("said_by", ""),
                        upscaler=req.get("upscaler", ""))
    if op == "record_block":
        return C.block(C.record(_game(req), req.get("route", ""), "worked", measured=_j(req, "measured"),
                                said_by=req.get("said_by", ""), upscaler=req.get("upscaler", "")))
    if op == "said_verdict":
        return C.said_verdict(req.get("body"))
    if op == "counts":
        return C.counts(_j(req, "rec"), req.get("body", ""))
    if op == "block":
        return C.block(_j(req, "rec"))
    if op == "parse":
        return C.parse(req["text"])
    if op == "for_game":
        return C.for_game(_j(req, "data"), _game(req))
    if op == "reports_for":
        return C.reports_for(_j(req, "data"), _exe(req))
    if op == "advice":
        return C.advice(_j(req, "entry"), req.get("route", ""), req.get("driver", ""))
    if op == "measured_note":
        return C.measured_note(_j(req, "entry"), req.get("route", ""))
    if op == "totals":
        return C.totals(_j(req, "data"))
    if op == "rate":
        return C.rate(_j(req, "counts"))
    if op == "driver_note":
        return C.driver_note(_j(req, "data"), req.get("driver", ""), req.get("route", ""))
    if op == "confidence":
        return C.confidence(int(req["w"]), int(req["n"]))
    if op == "ceiling":
        return C.ceiling(int(req["w"]), int(req["n"]))
    if op == "table":
        return C._table(_j(req, "data"), req["name"], req["key"])
    if op == "driver_key":
        return C._driver_key(req["v"])
    if op == "class_counts":
        return C.class_counts(_j(req, "data"), req.get("klass", ""))
    if op == "class_pick":
        return C.class_pick(_j(req, "data"), req.get("klass", ""), req.get("offer"), req.get("current", ""))
    if op == "class_words":
        return C.class_words(req.get("klass", ""))
    if op == "class_line":
        return C.class_line(_j(req, "data"), req.get("klass", ""), req.get("route", ""), req.get("offer"))
    if op == "rank_routes":
        return C.rank_routes(_j(req, "data"), _game(req), req.get("offer"), req.get("klass", ""),
                             req.get("driver", ""))
    if op == "driver_bad":
        return C.driver_bad(_j(req, "data"), req.get("driver", ""), req.get("route", ""))
    if op == "next_route":
        return C.next_route(_j(req, "data"), _game(req), req.get("tried", ""), req.get("offer"),
                            req.get("klass", ""))
    if op == "issue_url":
        return C.issue_url(_j(req, "rec"), req.get("note", ""))
    if op == "record_settings":
        return C.record(_game(req), req.get("route", ""), "worked", api=req.get("api", ""),
                        gpu_sm=_j(req, "gpu_sm"), measured=_j(req, "measured"), said_by=req.get("said_by", ""),
                        upscaler=req.get("upscaler", ""), settings=_j(req, "settings"))
    if op == "clean_settings":
        return C.clean_settings(_j(req, "raw"))
    if op == "record_bench":
        return C.record(_game(req), req.get("route", ""), "worked", api=req.get("api", ""),
                        gpu_sm=_j(req, "gpu_sm"), gpu_name=req.get("gpu_name", ""),
                        settings=_j(req, "settings"), bench=_j(req, "bench"))
    if op == "clean_bench":
        return C.clean_bench(_j(req, "raw"))
    if op == "bench_words":
        return C.bench_words(_j(req, "raw"))
    if op == "bench_rows":
        return C.bench_rows(_j(req, "samples"))
    if op == "bench_consts":
        return [C.BENCH_FPS[0], C.BENCH_FPS[1], list(C.BENCH_KEYS), C.MAX_BENCH_ROWS]
    if op == "settings_of":
        return C.settings_of(_j(req, "man"), req.get("route", ""))
    if op == "page_settings":
        return C.page_settings(_j(req, "settings"), req.get("route", ""))
    if op == "settings_row":
        return C.settings_row(_j(req, "sets"))
    if op == "worked_settings":
        return C.worked_settings(_j(req, "data"), _game(req), req.get("route", ""))
    if op == "untried_routes":
        return C.untried_routes(_j(req, "data"), _game(req), req.get("offer"), req.get("klass", ""),
                                req.get("driver", ""))
    if op == "untried_note":
        return C.untried_note(_j(req, "data"), _game(req), req.get("route", ""))
    if op == "consts":
        return [C.FEED_URL, C.CACHE_NAME, C.PAGE_URL, C.FRESH_SECONDS, C.MIN_REPORTS, C.MIN_MEASURED,
                C.MARKER, list(C.UPSCALER_CLASSES), C.MIN_CLASS, C.MIN_DRIVER, C.MIN_SETTINGS,
                list(C.SET_KEYS)]
    raise KeyError(op)


def _net_op(req):
    def fn():
        community._CACHED = None
        op = req["op"]
        if op == "fetch":
            return json.dumps(community.fetch(force=req.get("force", False)))
        if op == "cached":
            return json.dumps(community.cached())
        first = community.cached()
        p = net.CACHE / community.CACHE_NAME
        st = os.stat(p)
        p.write_bytes(req["rewrite"].encode("utf-8"))
        os.utime(p, ns=(st.st_atime_ns, st.st_mtime_ns))
        second = community.cached()
        return [json.dumps(first), json.dumps(second)]
    out = net_run(req, fn)
    out.pop("msg", None)
    return out


def py_answer(req: dict):
    if req["op"] in ("fetch", "cached", "cached_twice"):
        return _net_op(req)
    try:
        return {"ok": json.dumps(_answer(req))}
    except Exception as e:      # an uncaught exception is an answer too
        return {"err": type(e).__name__}


# ------------------------------------------------------------------ inputs

def wf(w, f):
    return {"worked": w, "failed": f}


ROUTES = list(dlss.ALL_ROUTES)
OFFERS = [None, [], ROUTES, list(reversed(ROUTES)), ["feeder", "standalone"], ["optiscaler", "native", "feeder"],
          ["", "feeder"], ["feeder", "feeder", "bridge"]]

# Values a hand-edited or cut list can hold where a count should be.
BADNUM = ["5", " 7 ", "1_0", "x", "", None, True, False, 2.7, -3, 0, 10 ** 30, 2 ** 53 + 1, [], {}, [1],
          "\u0661\u0662"]
BADNUM_TEXT = ["Infinity", "NaN", "-Infinity", "1e400", "1" * 4300]


def _num_texts():
    return [json.dumps(v) for v in BADNUM] + BADNUM_TEXT


def _hand_entries() -> list[str]:
    out = [None, "null", "{}", "[]", "[1]", '"x"', "0", "1"]
    E = [
        {"routes": {"feeder": wf(3, 4), "bridge": wf(1, 0)}},
        {"routes": {"feeder": wf(0, 6)}, "drivers": {"616.64": wf(0, 6)}},
        {"routes": {"feeder": wf(1, 9), "standalone": wf(4, 0)}, "drivers": {"616.92": wf(1, 9), "616.64": [1]}},
        {"routes": {"feeder": wf(1, 2), "bridge": wf(1, 2)}, "drivers": {"x": wf(0, 20)}},
        {"routes": {"a": wf(2, 1), "b": wf(2, 0), "c": wf(2, 3)}},
        {"routes": {"feeder": wf(5, 0)}, "drivers": "x"},
        {"routes": {"feeder": "x", "bridge": wf(5, 1)}},
        {"routes": [1, 2]}, {"routes": "abc"}, {"routes": {}}, {"routes": None},
        {"routes": {"feeder": wf("a", "b"), "bridge": wf(1, 9)}},
        {"routes": {"feeder": wf([1], [2]), "bridge": wf(1, 9)}},
        {"routes": {"feeder": wf(2.5, 3.0), "bridge": wf(True, 9)}},
        {"routes": {"feeder": wf(None, 6)}},
        {"routes": {"feeder": wf(3, None)}},
        {"routes": {"feeder": {"worked": 9}, "native": {"failed": 9}}, "drivers": {"616.64": wf("x", 9)}},
        {"routes": {"feeder": wf(10 ** 30, 1), "bridge": wf(1, 10 ** 30)}},
        {"routes": {"feeder": wf(1, 9)}, "drivers": {"616.64": wf(1, 9.5)}},
        {"routes": {"feeder": wf(1, 9)}, "drivers": {"616.64": wf("a", 9)}},
        {"routes": {"feeder": wf(6, 0)}, "drivers": {"": wf(0, 6)}},
        {"measured": {"feeder": {"n": 3, "res": 75, "ms": 4.25, "fps": 61.5}}},
        {"measured": {"optiscaler": {"n": 4, "res": 66.6, "ms": 7, "fps": 0}}},
        {"measured": {"feeder": {"n": 2, "res": 75}, "bridge": {"n": 5, "res": 50, "fps": 59.5}}},
        {"measured": {"a": {"n": 5, "res": 50}, "b": {"n": 5, "res": 60}}},
        {"measured": {"a": {"n": True, "res": 50}, "b": {"n": 3.9, "res": True, "ms": True}}},
        {"measured": {"a": {"n": "5", "res": 50}}},
        {"measured": {"a": {"n": 3, "res": 0}}},
        {"measured": {"a": {"n": 3, "res": "75"}}},
        {"measured": {"a": {"n": 3, "res": 10 ** 400, "ms": 10 ** 400}}},
        {"measured": {"a": {"n": 3, "res": 75, "ms": 0.05, "fps": 0.5}}},
        {"measured": {"a": {"n": 3, "res": 75, "ms": 2.25, "fps": 2.5}}},
        {"measured": {"a": {"n": 3, "res": -75.9, "ms": -1.15, "fps": 1e300}}},
        {"measured": {"a": [1], "b": "x"}}, {"measured": [1]}, {"measured": "x"}, {"measured": {}},
        {"measured": {"a": {"n": 10 ** 30, "res": 75}}},
    ]
    out += [json.dumps(e) for e in E]
    out += ['{"measured": {"a": {"n": 3, "res": NaN, "ms": NaN}}}', '{"measured": {"a": {"n": 3, "res": Infinity}}}',
            '{"measured": {"a": {"n": NaN, "res": 5}}}', '{"measured": {"a": {"n": Infinity, "res": 5}}}',
            '{"routes": {"feeder": {"worked": NaN, "failed": 9}}}',
            '{"routes": {"feeder": {"worked": 1, "failed": Infinity}}, "drivers": {"616.64": {"worked": 0, "failed": Infinity}}}',
            '{"measured": {"a": {"n": 3, "res": 75, "fps": 1e400}}}']
    return out


def _hand_data() -> list[str]:
    games = {
        "game.exe": {"routes": {"feeder": wf(1, 6), "standalone": wf(3, 0)}, "drivers": {"616.64": wf(1, 6)}},
        "other.exe": {"routes": {"bridge": wf(9, 1), "feeder": [1], "renodx": wf(0, 4)},
                      "drivers": {"616.56": wf(9, 1), "617.14": wf(0, 0)}},
        "zero.exe": {"routes": {"feeder": wf(0, 3)}},
        "\u00f6.exe": {"routes": {"native": wf(2, 2)}},
        "neg.exe": {"routes": {"feeder": wf(5, -5), "bridge": wf(-2, 9)}},
    }
    by_class = {"DX12/none": {"feeder": wf(10, 30), "standalone": wf(25, 5), "bridge": wf(3, 3),
                              "uplift": wf(40, 0)},
                "DX12/dlss": {"optiscaler": wf(171, 35), "native": wf(3, 1), "upstream": wf(9, 5)},
                "DX11/none": {"feeder": wf(16, 6), "renodx": "x"}}
    by_driver = {"616.64": {"feeder": wf(7, 21), "standalone": wf(5, 6)},
                 "616.92": {"feeder": wf(5, 20)},
                 "617.14": {"feeder": wf(16, 6), "standalone": wf(10, 1)},
                 "621.40": {"feeder": wf(30, 0)},
                 "abc": {"feeder": wf(30, 0)},
                 "600.1": {"feeder": wf(30, 0)},
                 "616.64.1": {"feeder": wf(29, 1)},
                 "x": [1]}
    D = [
        {}, {"games": games}, {"games": games, "by_class": by_class, "by_driver": by_driver},
        {"games": games, "by_driver": {}}, {"games": games, "by_driver": []}, {"by_driver": "x"},
        {"games": None}, {"games": []}, {"games": "x"}, {"games": [1]}, {"games": {"a.exe": []}},
        {"games": {"a.exe": {"routes": []}}}, {"games": {"a.exe": {"routes": "x"}}},
        {"games": {"a.exe": {"routes": {"feeder": "x"}}, "b.exe": 5}},
        {"games": {"a.exe": {"routes": {"feeder": wf("5", " 7 ")}, "drivers": {"d": wf(1, 2)}}}},
        {"games": {"a.exe": {"routes": {"feeder": wf("x", 1)}}}},
        {"games": {"a.exe": {"routes": {"feeder": wf(2.7, 1.2)}}}},
        {"games": {"a.exe": {"drivers": [1]}}}, {"games": {"a.exe": {"drivers": {"d": "x"}}}},
        {"games": {"a.exe": {"routes": {"feeder": wf(10 ** 30, 10 ** 30)}}}},
        {"by_class": by_class}, {"by_class": []}, {"by_class": {"DX12/none": []}},
        {"by_class": {"DX12/none": {"feeder": wf(1, 30), "standalone": wf(10 ** 400, 0)}}},
        {"by_class": {"DX12/none": {"feeder": wf(20, 20), "standalone": wf(30, 10)}}},
        {"by_class": {"DX12/none": {"feeder": wf(1, 40), "standalone": wf(40, 0), "bridge": wf(40, 0)}}},
        {"by_class": {"DX12/none": {"feeder": wf(1, 40), "renodx": wf(39, 1), "standalone": wf(40, 0)}}},
        {"by_class": {"DX12/none": {"feeder": wf(50, -10), "bridge": wf(40, 0)}}},
        {"by_driver": by_driver, "games": {"x.exe": {"drivers": {"616.64": wf(3, 30)}}}},
        {"by_driver": {"616.64": {"feeder": wf(10, 0)}, "617.0": {"feeder": wf(10 ** 30, 0)}}},
        {"games": games, "by_class": {"DX12/none": {"bridge": wf(5, 0)}}},
        # 616.64: the feeder 4 of 18 there, 103 of 197 everywhere (driver_bad)
        {"games": {"a.exe": {"routes": {"feeder": wf(103, 94), "standalone": wf(3, 1)}},
                   "b.exe": {"routes": {"standalone": wf(0, 1), "bridge": wf(0, 2)}}},
         "by_driver": {"616.64": {"feeder": wf(4, 14), "standalone": wf(5, 5)}, "621.40": {"feeder": wf(10, 0)},
                       "x": [1], "y": {"feeder": "x"}}},
    ]
    out = [json.dumps(d) for d in D]
    out += ["null", "[]", "[1]", '"x"', "1", "true",
            '{"games": {"a.exe": {"routes": {"feeder": {"worked": Infinity}}}}}',
            '{"games": {"a.exe": {"routes": {"feeder": {"worked": NaN}}}}}',
            '{"games": {"a.exe": {"routes": {"feeder": {"worked": 1e400}}}}}',
            '{"games": {"a.exe": {"routes": {"feeder": {"worked": 1}}}, "a.exe": {"routes": {"bridge": {"worked": 7}}}}}']
    return out


def _recorded() -> list[str]:
    out = []
    for p in (ROOT / "docs" / "compatibility.json",
              Path(os.environ.get("LOCALAPPDATA", "")) / "dlss5-autopilot" / "cache" / "compatibility.json"):
        try:
            out.append(p.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            pass
    return out


def _verdict_strings() -> list[str]:
    out = []
    try:
        base = json.loads((ROOT / "_tools" / "verdict_baseline.json").read_text(encoding="utf-8"))
        out += [v.get("verdict", "") for v in base.values() if isinstance(v, dict)]
    except (OSError, ValueError):
        pass
    for row in verdicts.CHAIN:
        for s in row[2]:
            out.append(s)
            out.append(s.upper() + " and then some")
    for x in getattr(verdicts, "NOT_A_ROUTE", ()):
        out.append(x if isinstance(x, str) else str(x))
    out += ["", "   ", "Working.", "it worked fine", "- api: DX12"]
    return list(dict.fromkeys(out))


def _bodies() -> list[str]:
    out = [None, "", "one", "a\n\nb", "a\n\nb\n\nc", "a\r\n\r\nb\r\n\r\nc", "a\n\n  - api: x\n\nc",
           "a\n\n\n\nc", "a\n\n \u2003 verdict here \x1c\n\n- api: DX12\n- build: 1"]
    for v in _verdict_strings():
        out.append(f"**Game** worked on the `feeder` route.\n\n{v}\n\n- api: DX12\n- build: 0.15\n")
    return out


def _records() -> list[str]:
    R = [
        {"v": 1, "result": "worked"}, {"v": 1, "result": "failed", "by": "person"},
        {"v": 1, "result": "failed", "by": "crash"}, {"v": 1, "result": "failed", "by": "other"},
        {"v": 1, "result": "failed", "by": None}, {"v": 1, "result": "failed", "by": ["person"]},
        {"v": 1.0, "result": "worked"}, {"v": True, "result": "worked"}, {"v": "1", "result": "worked"},
        {"v": 2, "result": "worked"}, {"v": 1, "result": "WORKED"}, {"v": 1},
        {"v": 1, "exe": "game.exe", "game": "Game \u00f6 \u4e2d", "api": "DX12", "route": "feeder", "build": "0.15.1",
         "sm": "sm_89", "gpu": "NVIDIA GeForce RTX 4060 Ti", "driver": "617.14", "tool": "2.1.1",
         "result": "worked", "res": 75, "ms": 3.21, "fps": 61.5, "by": "person", "up": "none"},
        {"v": 1, "exe": "game.exe", "route": "optiscaler", "result": "failed", "res": 50, "ms": 7, "up": "dlss"},
        {"v": 1, "game": "", "exe": "", "route": None, "result": "failed", "res": 0, "fps": 60, "up": "fsr"},
        {"v": 1, "game": "x", "route": "feeder", "result": "worked", "res": 100, "fps": 30.0, "up": "xess"},
        {"v": 1, "game": "x", "result": "worked", "up": ["dlss"]},
        {"v": 1, "game": "x", "result": "worked", "up": {"a": 1}},
        {"v": 1, "game": ["a", 1], "result": "worked", "api": 12, "gpu": None, "build": 0},
        {"z": 1, "a": {"y": [1, 2.5, None, True], "b": "\u00e9\u20ac\U0001f600"}, "v": 1, "result": "worked"},
        [1, 2], "x",
    ]
    out = [json.dumps(r) for r in R]
    out += ['{"v": 1, "result": "worked", "game": "\\udc80bad"}', '{"v": 1, "result": "worked", "ms": NaN, "fps": Infinity}',
            '{"v": 1, "result": "worked", "res": 1e400}', "null"]
    return out


# "set" values a hand-written block, an older install record or a future
# one can hold (3.0.0: apply what worked).
SETS = [None, {}, [], "x", 3, True,
        {"fg": True, "mv": 3, "nr": "310.8.0-RTX40", "ob": "wilsjo2", "pa": 2, "pr": 0, "st": 1, "wa": 75},
        {"wa": 75, "pa": 2}, {"pa": 2, "wa": 75}, {"pa": 3, "wa": 75}, {"pa": 1, "st": 2}, {"pa": 1.0}, {"pa": 2, "wa": 75, "zz": 1},
        {"fg": 1, "mv": True, "pa": 0, "pr": 64, "st": -1, "wa": 24},
        {"fg": False, "mv": 15, "pa": 10, "pr": 63, "st": 15, "wa": 100},
        {"wa": 75.0, "pa": 2.5, "pr": -0.0, "st": 1e300, "mv": "3"}, {"nr": "", "ob": "a" * 40},
        {"nr": "a" * 41, "ob": "x-->y"}, {"nr": "x<y", "ob": "w\u00f6"}, {"nr": "310.8 (sm_89)+a_b,c"},
        {"nr": "310.8 (sm_89)+a_b"}, {"nr": ["x"], "ob": {"a": 1}, "fg": None},
        {"pa": 10 ** 30, "wa": -(10 ** 30)}, {"FG": True, "Pa": 2}, {"set": {"pa": 2}}]
SET_TEXTS = [json.dumps(s) for s in SETS] + ['{"wa": NaN, "pa": Infinity, "pr": -Infinity}', '{"wa": 1e400}',
                                             '{"nr": "\\udc80"}', '{"pa": 2, "pa": 3}']

MANS = [None, [], "x", {}, {"path": "optiscaler"}, {"path": 3},
        {"path": "optiscaler", "nr": {"WorkingScale": 0.75, "Passes": 2, "Style": 1, "Preset": 2},
         "opti_build": "wilsjo2", "fg": True, "components": {"dlssnr": "310.8.0-RTX40"}},
        {"path": "optiscaler", "nr": {"WorkingScale": 0.745}, "opti_build": "", "components": []},
        {"path": "optiscaler", "nr": {"WorkingScale": 0.125, "Style": None, "Preset": "2"}, "fg": "yes"},
        {"path": "optiscaler", "nr": {"WorkingScale": 1}, "fg": None},
        {"path": "optiscaler", "nr": {"WorkingScale": True}}, {"path": "optiscaler", "nr": {"WorkingScale": 2}},
        {"path": "optiscaler", "nr": {"WorkingScale": 0}}, {"path": "optiscaler", "nr": {"WorkingScale": 1.0}},
        {"path": "optiscaler", "nr": {"WorkingScale": 0.005}}, {"path": "optiscaler", "nr": {"WorkingScale": 0.255}},
        {"path": "optiscaler", "nr": [1]},
        {"path": "feeder", "provider": 3, "mfg": False, "feed_cfg": {}},
        {"path": "feeder", "provider": 4, "mfg": True, "feed_cfg": {"preset": 5, "work_resolution": 66}},
        {"path": "feeder", "provider": 2.0, "feed_cfg": {"preset": None, "work_resolution": "75"}},
        {"path": "feeder", "feed_cfg": [1], "components": {"dlssnr": "x>y"}},
        {"path": "bridge", "provider": 3, "feed_cfg": {"preset": 6}}, {"path": "renodx", "provider": 1},
        {"path": "remix", "provider": 3, "components": {"dlssnr": "310.8.0-RTX40"}}]
MAN_TEXTS = [json.dumps(m) for m in MANS] + ['{"path": "optiscaler", "nr": {"WorkingScale": NaN}}',
                                             '{"path": "optiscaler", "nr": {"WorkingScale": 1e400}}']


def _manifests() -> list[str]:
    """This machine's own install records, read only."""
    import glob
    out = []
    for f in sorted(glob.glob(os.path.join(os.environ.get("TEMP", ""), "dlss5-pages-games", "*",
                                           "dlss5-autopilot.json")))[:20]:
        try:
            out.append(Path(f).read_text(encoding="utf-8"))
        except OSError:
            pass
    return out


def _settings_datas() -> list[str]:
    def row(n, of, s):
        return {"n": n, "of": of, "set": s}

    def G(rows, routes=None):
        entry = {"settings": rows}
        if routes is not None:
            entry["routes"] = routes
        return json.dumps({"games": {"game.exe": entry}})
    good = {"pa": 2, "wa": 75}
    return [G({"optiscaler": row(3, 4, good)}), G({"optiscaler": row(2, 2, good)}),
            G({"optiscaler": row(5, 4, good)}), G({"optiscaler": row(3, 3, {})}),
            G({"optiscaler": row(3, 3, {"zz": 1})}), G({"optiscaler": row(3.0, 3.5, good)}),
            G({"optiscaler": row(True, 9, good)}), G({"optiscaler": row("3", 9, good)}),
            G({"optiscaler": row(10 ** 30, 10 ** 31, good)}), G({"optiscaler": [1]}), G([1]), G("x"),
            G({"feeder": row(4, 4, {"mv": 3, "pr": 0, "wa": 100})}),
            G({"optiscaler": row(3, 9, good)}, {"feeder": wf(0, 3), "optiscaler": wf(0, 1)}),
            G({}, {"feeder": wf(0, 3), "bridge": wf(0, 0)}), G({}, {"feeder": wf(1, 3)}),
            G({}, {"feeder": wf(0, 3), "bridge": "x"}), G({}, {"feeder": wf("x", 3)}), G({}, "abc"),
            G({}, [1]), G({}, {"feeder": wf(-3, 3)}), G({}, {"uplift": wf(0, 2)}),
            json.dumps({"games": [1]}), json.dumps({"games": {"game.exe": [1]}}), "null", "[]"]


def _parse_texts() -> list[str]:
    M = community.MARKER
    out = ["", "nothing", f"<!-- {M}", f"<!-- {M} -->", f"<!-- {M}\n{{}}\n{M} -->",
           f"<!-- {M}\n{{\"v\": 1, \"result\": \"worked\"}}\n{M} -->",
           f"x <!-- {M}\n  {{\"v\": 1, \"result\": \"failed\", \"exe\": \"a.exe\"}}  \n{M} --> y",
           f"<!-- {M}\n{{bad\n{M} -->", f"<!-- {M}\n[1]\n{M} -->",
           f"<!-- {M}\n\ufeff{{\"v\": 1, \"result\": \"worked\"}}\n{M} -->",
           f"<!-- {M}\n{'[' * 5000}{']' * 5000}\n{M} -->",
           # gate 3.0: a hostile body is "not a record", never an exception
           f"<!-- {M}" + "[" * 100000, f"<!-- {M}\n" + "[" * 100000 + f"\n{M} -->",
           f"<!-- {M}\n" + '{"v": 1, "result": "worked", "x": ' + "{\"a\": " * 4000 + "1" + "}" * 4001,
           f"<!-- {M}\n{{\"v\": 1, \"result\": \"worked\", \"n\": {'7' * 5000}}}\n{M} -->",
           f"<!-- {M}\n{{\"v\": 1, \"result\": \"worked\", \"v\": 2}}\n{M} -->",
           f"<!-- {M}\n{{\"v\": 1, \"result\": \"worked\"}}\n{M} --> <!-- {M}\n{{\"v\": 2}}\n{M} -->",
           f"\u00f6\u4e2d<!-- {M}\n{{\"v\": 1, \"result\": \"worked\", \"g\": \"\\u00f6\"}}\n{M} -->"]
    for r in _records():
        out.append("body\n" + f"\n\n<!-- {M}\n{r}\n{M} -->\n")
    for s in SET_TEXTS:
        out.append(f"<!-- {M}\n" + '{"v": 1, "result": "worked", "exe": "a.exe", "set": ' + s
                   + f', "z": 1}}\n{M} -->')
    return out


# The benchmark a shared result carries (3.0): every edge of every range,
# hostile types, and rows by card over many and hostile samples.
BENCH_TEXTS = ["null", "[]", '"x"', "{}", '{"on": 60}', '{"off": 60}', '{"on": 60, "off": 72}',
               '{"on": 58.14, "off": 71.95, "w": 1920, "h": 1080, "s": 60}',
               '{"on": 1, "off": 2000, "w": 320, "h": 240, "s": 10}',
               '{"on": 0.99, "off": 2000.01}', '{"on": 2001, "off": 60}', '{"on": true, "off": 60}',
               '{"on": "60", "off": 60}', '{"on": NaN, "off": 60}', '{"on": Infinity, "off": 60}',
               '{"on": 60, "off": 1e400}', '{"on": 0.05, "off": 0.15}', '{"on": 2.675, "off": 1.005}',
               '{"on": 60.0, "off": 72.0, "w": 319, "h": 16385, "s": 301}',
               '{"on": 60, "off": 72, "w": 1920.0, "h": 1080.5, "s": true}',
               '{"on": 60, "off": 72, "w": 99999999999999999999999, "h": -1, "s": 9}',
               '{"on": 60, "off": 72, "w": 3840, "x": 1, "set": {}}',
               '{"on": 12345678901234567890, "off": 60}', '{"on": 60, "off": 72, "h": 2160}',
               '{"on": 59.95, "off": 72.05, "s": 300.0}', '{"on": 60, "on": 61, "off": 72}']


def _bench_samples():
    import random
    rnd = random.Random(7)
    gpus = ["NVIDIA GeForce RTX 4060 Ti", "RTX 4060 Ti", "NVIDIA GeForce RTX 5090", " GeForce  RTX 3080 ",
            "NVIDIA ", "", "RTX \u00f6", "RTX\t4090", "A" * 60, "NVIDIA GeForce " + "B" * 50, 3, None]
    routes = ["optiscaler", "feeder", "Feeder", "x", "standalone", "renodx", "a" * 21, "opti-scaler", 1]
    out = []
    for n in range(1, 40):
        smp = []
        for _ in range(n):
            g, r = rnd.choice(gpus), rnd.choice(routes)
            b = json.loads(rnd.choice(BENCH_TEXTS[6:]).replace("NaN", "null").replace("Infinity", "null")
                           .replace("1e400", "null"))
            smp.append({"gpu": g, "route": r, "bench": b})
        out.append(json.dumps(smp))
    out += ["null", "[]", "{}", "[1, null, []]", '[{"gpu": "RTX 4090", "route": "feeder"}]',
            json.dumps([{"gpu": "RTX 4090 #%d" % i, "route": "feeder", "bench": {"on": 60 + i, "off": 70}}
                        for i in range(60)] + [{"gpu": "RTX 4090 #7", "route": "feeder",
                                                "bench": {"on": 30, "off": 40}}]),
            json.dumps([{"gpu": "RTX 4090", "route": "feeder", "bench": {"on": v, "off": 100 - v}}
                        for v in (60, 61.25, 59.75, 62.05)])]
    return out


def _bench_records():
    out = []
    for b in BENCH_TEXTS:
        rec = {"v": 1, "exe": "game.exe", "game": "G", "route": "optiscaler", "result": "worked",
               "gpu": "RTX 4090", "bench": json.loads(b.replace("NaN", "null").replace("Infinity", "null")
                                                      .replace("1e400", "null"))}
        out.append(json.dumps(rec))
    out.append('{"v": 1, "result": "failed", "bench": NaN}')
    out.append('{"v": 1, "result": "worked", "route": "feeder", "res": 75, "bench": {"on": 60, "off": 72, "w": 1920}}')
    return out


def requests(base: Path, games: list[Path]):
    yield {"op": "consts"}
    yield {"op": "bench_consts"}
    for b in BENCH_TEXTS:
        yield {"op": "clean_bench", "raw": b}
        yield {"op": "bench_words", "raw": b}
        yield {"op": "record_bench", "game": {"exe": "C:/g/game.exe", "name": "G"}, "route": "optiscaler",
               "bench": b, "gpu_name": "NVIDIA GeForce RTX 4060 Ti", "gpu_sm": "89"}
        yield {"op": "record_bench", "game": None, "route": "feeder", "bench": b, "settings": '{"wa": 75}'}
    for smp in _bench_samples():
        yield {"op": "bench_rows", "samples": smp}
    for r in _bench_records():
        yield {"op": "block", "rec": r}
        yield {"op": "issue_url", "rec": r, "note": ""}
        yield {"op": "parse", "text": "x <!-- autopilot-report\n" + r + "\nautopilot-report -->"}
    # what worked, set how (3.0.0)
    SROUTES = ["", "optiscaler", "feeder", "bridge", "remix", "renodx", "x"]
    for s in SET_TEXTS:
        yield {"op": "clean_settings", "raw": s}
        for route in SROUTES:
            yield {"op": "page_settings", "settings": s, "route": route}
        yield {"op": "record_settings", "game": {"exe": "C:/g/game.exe", "name": "G"}, "route": "optiscaler",
               "settings": s}
        yield {"op": "record_settings", "game": None, "route": "feeder", "settings": s,
               "measured": '{"res": 75}', "said_by": "person", "upscaler": "none", "gpu_sm": "89"}
    yield {"op": "record_settings", "game": None, "route": "feeder"}
    for m in MAN_TEXTS + _manifests():
        for route in SROUTES:
            yield {"op": "settings_of", "man": m, "route": route}
    for i in range(len(SET_TEXTS)):
        yield {"op": "settings_row", "sets": "[" + ",".join(SET_TEXTS[i:i + 4] * (1 + i % 3)) + "]"}
    for sets in ("null", "[]", '"x"', '{"a": 1}', "[[], {}, null]",
                 json.dumps([{"pa": 3}, {"pa": 2}, {"pa": 3}, {"pa": 2}]),
                 json.dumps([{"pa": 2, "wa": 75}, {"wa": 75, "pa": 2}, {"pa": 3}, {"wa": 75, "pa": 2, "x": 1}]),
                 json.dumps([{"nr": "b"}, {"nr": "a"}, {"nr": "B"}, {"nr": "a"}, {"nr": "b"}])):
        yield {"op": "settings_row", "sets": sets}
    SGAMES = [None, {"exe": "C:/g/game.exe"}, {"exe": "C:/g/GAME.EXE"}, {"exe": "C:/g/other.exe"}]
    for d in _settings_datas():
        for g in SGAMES:
            for route in ("optiscaler", "feeder", "bridge", ""):
                yield {"op": "worked_settings", "data": d, "game": g, "route": route}
                yield {"op": "untried_note", "data": d, "game": g, "route": route}
            for off in OFFERS + [["uplift", "feeder", "bridge"]]:
                yield {"op": "untried_routes", "data": d, "game": g, "offer": off}
    for r in ROUTES + ["", "nope", "Feeder"]:
        yield {"op": "route_name", "route": r}
    for api in ["DX12", " dx11 ", "", None, "vulkan", "\u00df", "\x1c DX9 \x85"]:
        for native in (True, False):
            for up in ("", "fsr", "xess", "none", "FSR", "x"):
                yield {"op": "game_class", "api": api, "native": native, "upscaler": up}
    for k in ["DX12/dlss", "dx11/none", "VULKAN/fsr", "OPENGL/xess", "UNKNOWN/x", "DX8", "", "/none", "x/y/z",
              "DX10/", "\u00df/dlss"]:
        yield {"op": "class_words", "klass": k}
    # records
    G = [None, {"exe": "C:/g/Game.EXE", "name": "Game \u00f6" * 20, "api": "dx12"}, {"exe": None, "name": None},
         {"exe": "C:/g/", "name": "", "api": None}]
    M = [None, "null", "{}", "[]", "[1]", '"x"', '{"res": 75.9, "ms": 3.14159, "fps": 59.999}',
         '{"res": true, "ms": false, "fps": "60"}', '{"res": 1e400}', '{"res": Infinity}', '{"res": NaN}',
         '{"ms": NaN, "fps": Infinity}', '{"ms": 0.125, "fps": 2.675}', '{"ms": 1.005, "fps": -0.001}',
         '{"ms": 100000000000000000000000000000, "fps": 1e300}',
         '{"ms": ' + "1" * 400 + '}', '{"res": -3.7, "other": 1}', '{"res": 12345678901234567890}']
    for g in G:
        for m in M:
            for by in ("", "person", "crash", "x"):
                for up in ("", "dlss", "fsr", "none", "x"):
                    yield {"op": "record", "game": g, "route": "feeder", "result": '"worked"', "measured": m,
                           "said_by": by, "upscaler": up, "gpu_sm": "89", "api": "", "gpu_name": "N" * 50}
                yield {"op": "record_block", "game": g, "route": "standalone", "measured": m, "said_by": by,
                       "upscaler": "xess"}
        for sm in ("null", "0", "89", "89.0", '"86"', "true", "[]"):
            yield {"op": "record", "game": g, "route": "", "result": "null", "gpu_sm": sm, "api": "vulkan",
                   "build": "b", "driver": "d", "version": "v"}
    # said_verdict / counts / block / parse / issue_url
    bodies = _bodies()
    recs = _records()
    for b in bodies:
        yield {"op": "said_verdict", "body": b}
        for r in recs[:6] + ["[1]"]:
            yield {"op": "counts", "rec": r, "body": b or ""}
    for r in recs:
        yield {"op": "block", "rec": r}
        for note in ("", "  a note \n", "\u00f6 & ?=#%"):
            yield {"op": "issue_url", "rec": r, "note": note}
    for t in _parse_texts():
        yield {"op": "parse", "text": t}
    # issue_url -> body -> parse/counts/said_verdict round trip
    for r in recs[:16]:
        try:
            url = community.issue_url(json.loads(r), "a note")
        except Exception:
            continue
        body = urllib.parse.unquote(url.split("&body=", 1)[1])
        yield {"op": "parse", "text": body}
        yield {"op": "said_verdict", "body": body}
        yield {"op": "counts", "rec": r, "body": body}
    # rate / confidence / ceiling / driver_key
    for t in _num_texts():
        yield {"op": "rate", "counts": '{"worked": %s, "failed": 3}' % t}
        yield {"op": "rate", "counts": '{"worked": 3, "failed": %s}' % t}
    for t in ["null", "{}", "[]", "[1]", '"x"', "0", "1", '{"worked": 4}', '{"failed": 4}']:
        yield {"op": "rate", "counts": t}
    W = [0, 1, 2, 9, 12, 30, -1, 5, 10 ** 15, 2 ** 53 + 1, 2 ** 63 + 7, 2 ** 64 - 3, 3 ** 39, 10 ** 200, 10 ** 400]
    for w in W:
        for n in W + [3, 20, 40]:
            yield {"op": "confidence", "w": str(w), "n": str(n)}
            yield {"op": "ceiling", "w": str(w), "n": str(n)}
    for v in ["616.64", "616.64.1", "abc", "", "1._2", " 616 . 64", "\u0661\u0662.3", "1" * 5000, "1..2", "-1.2"]:
        yield {"op": "driver_key", "v": v}
    # entries
    for e in _hand_entries():
        for route in ("", "feeder", "bridge", "nope", "a"):
            for drv in ("", "616.64", "616.92", "x"):
                yield {"op": "advice", "entry": e, "route": route, "driver": drv}
            yield {"op": "measured_note", "entry": e, "route": route}
    # whole lists
    datas = _hand_data()
    recorded = _recorded()
    klasses = ["DX12/none", "DX12/dlss", "DX11/none", "", "VULKAN/none", "x"]
    GAMES = [None, {"exe": "C:/g/game.exe"}, {"exe": "C:/g/OTHER.EXE"}, {"exe": "C:/g/zero.exe"},
             {"exe": "C:/g/\u00f6.exe"}, {"exe": "C:/g/neg.exe"}, {"exe": "C:/g/a.exe"}, {"exe": "C:/g/none.exe"}]
    for d in datas:
        yield {"op": "totals", "data": d}
        for g in GAMES:
            yield {"op": "for_game", "data": d, "game": g}
            if g and g.get("exe"):
                yield {"op": "reports_for", "data": d, "exe": g["exe"], "exe_kind": "path"}
                yield {"op": "reports_for", "data": d, "exe": Path(g["exe"]).name.upper(), "exe_kind": "str"}
            for k in klasses[:4]:
                for off in OFFERS:
                    for drv in ("", "616.64", "x"):
                        yield {"op": "rank_routes", "data": d, "game": g, "offer": off, "klass": k, "driver": drv}
                    yield {"op": "untried_routes", "data": d, "game": g, "offer": off, "klass": k, "driver": "616.64"}
                for route in ("feeder", "", "bridge", "standalone"):
                    yield {"op": "untried_note", "data": d, "game": g, "route": route}
                    yield {"op": "worked_settings", "data": d, "game": g, "route": route}
                for tried in ("feeder", "", "bridge", "standalone"):
                    for off in OFFERS[:4] + OFFERS[6:]:
                        yield {"op": "next_route", "data": d, "game": g, "tried": tried, "offer": off, "klass": k}
        yield {"op": "reports_for", "data": d, "exe": None}
        for drv in ("616.64", "616.92", "617.14", "621.40", "abc", "", "x", "d", "616.64.1"):
            for route in ("", "feeder", "standalone", "bridge"):
                yield {"op": "driver_note", "data": d, "driver": drv, "route": route}
                yield {"op": "driver_bad", "data": d, "driver": drv, "route": route}
        for k in klasses:
            yield {"op": "class_counts", "data": d, "klass": k}
            for name in ("by_class", "by_driver", "games"):
                yield {"op": "table", "data": d, "name": name, "key": k}
            for cur in ("feeder", "optiscaler", "native", "standalone", ""):
                for off in OFFERS:
                    yield {"op": "class_pick", "data": d, "klass": k, "offer": off, "current": cur}
                    yield {"op": "class_line", "data": d, "klass": k, "route": cur, "offer": off}
    # the published list as recorded, every game in it
    for text in recorded:
        data = json.loads(text)
        yield {"op": "totals", "data": text}
        klasses = list((data.get("by_class") or {}).keys()) + [""]
        drivers = list((data.get("by_driver") or {}).keys())
        for k in klasses:
            yield {"op": "class_counts", "data": text, "klass": k}
            for cur in ROUTES:
                yield {"op": "class_pick", "data": text, "klass": k, "offer": ROUTES, "current": cur}
                yield {"op": "class_line", "data": text, "klass": k, "route": cur, "offer": ROUTES}
        for drv in drivers + ["", "1.0"]:
            for route in [""] + ROUTES:
                yield {"op": "driver_note", "data": text, "driver": drv, "route": route}
                yield {"op": "driver_bad", "data": text, "driver": drv, "route": route}
        for exe, entry in (data.get("games") or {}).items():
            et = json.dumps(entry)
            g = {"exe": "C:/g/" + exe}
            routes = list((entry.get("routes") or {}).keys())
            drvs = list((entry.get("drivers") or {}).keys())
            for route in [""] + routes + ["feeder"]:
                for drv in [""] + drvs[:3]:
                    yield {"op": "advice", "entry": et, "route": route, "driver": drv}
                yield {"op": "measured_note", "entry": et, "route": route}
            yield {"op": "reports_for", "data": text, "exe": g["exe"], "exe_kind": "path"}
            for k in ("", klasses[0] if klasses else ""):
                for drv in drivers + ["", "1.0"]:
                    yield {"op": "rank_routes", "data": text, "game": g, "offer": ROUTES, "klass": k, "driver": drv}
                for tried in routes[:3] + ["feeder"]:
                    yield {"op": "next_route", "data": text, "game": g, "tried": tried, "offer": ROUTES, "klass": k}
    # fetch / cached on the fake network, the cache in each request's folder
    U = community.FEED_URL
    good = json.dumps({"games": {"a.exe": {"routes": {"feeder": wf(1, 2)}}}}, indent=1)
    cache = "cache/" + community.CACHE_NAME
    n = 0

    def q(op, setup=(), netspec=None, **kw):
        nonlocal n
        n += 1
        r = {"op": op, "dir": str(base / "net" / f"q{n}"), "setup": list(setup)}
        if netspec is not None:
            r["net"] = {U: netspec}
        r.update(kw)
        return r

    def ok(body, status=200):
        return {"status": status, "body": body}

    def hx(b):
        return {"status": 200, "hex": b.hex()}
    fresh = {"path": cache, "text": '{"old": 1}', "age": 60}
    stale = {"path": cache, "text": '{"old": 1}', "age": 7 * 3600}
    for force in (False, True):
        for setup in ((), (fresh,), (stale,), ({"path": cache, "text": "[1, 2]", "age": 60},),
                      ({"path": cache, "text": "{bad", "age": 60},),
                      ({"path": cache, "hex": "fffe7b7d", "age": 60},),
                      ({"path": cache, "text": "[" * 5000 + "]" * 5000, "age": 60},),
                      ({"path": cache, "text": "[" * 5000 + "]" * 5000, "age": 7 * 3600},),
                      ({"path": cache, "dir": True},),
                      ({"path": cache, "text": '{"old": 1}', "age": 7 * 3600, "attrs": 2},),
                      ({"path": "cache", "text": "a file where the folder goes"},)):
            for spec in (ok(good), ok("[1]"), ok("{bad"), ok("\ufeff{}"), hx(b'{"a": "\xff"}'), ok(""),
                         ok('{"n": NaN, "big": 1e400, "i": ' + "9" * 30 + '}'), ok("[" * 5000 + "]" * 5000),
                         {"exc": {"cls": "URLError", "reason": "down"}},
                         {"exc": {"cls": "HTTPError", "msg": "Not Found", "code": 404}},
                         [{"exc": {"cls": "HTTPError", "msg": "busy", "code": 503}}, ok('{"b": 2}')],
                         ok('{"x": "a\\nb", "y": 1}\n\n')):
                yield q("fetch", setup, spec, force=force)
    for setup in ((), (fresh,), ({"path": cache, "text": "[1]"},), ({"path": cache, "text": "{bad"},),
                  ({"path": cache, "hex": "efbbbf7b7d"},), ({"path": cache, "text": "[" * 5000 + "]" * 5000},),
                  ({"path": cache, "dir": True},), ({"path": "cache", "text": "x"},),
                  ({"path": cache, "text": '{"a":\r\n 1}'},)):
        yield q("cached", setup)
    yield q("cached_twice", (fresh,), rewrite='{"new": 2}')
    yield q("cached_twice", ({"path": cache, "text": "[1]"},), rewrite='{"new": 2}')


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
#   community-fetch   fetch()/cached() never raise: a cache that nests too
#                     deep or is not a dict is no cache, and a FILE where the
#                     cache folder goes is no cache either
#   community-counts  every count read through one rule (_cnt): a number as
#                     it is, a string int() of it or 0, NaN/Infinity/other 0;
#                     a work area or a cost of NaN/Infinity is none; a tried
#                     count too big for a float is worth nothing (0.0)
import contextlib  # noqa: E402
import math  # noqa: E402
import time as _time  # noqa: E402

C = community
_ORIG = {k: getattr(C, k) for k in ("fetch", "cached", "advice", "measured_note", "totals", "rate",
                                    "confidence")}


def _cnt(v):
    if isinstance(v, int):
        return v
    if isinstance(v, float):
        return v if math.isfinite(v) else 0
    if isinstance(v, str):
        try:
            return int(v)
        except ValueError:
            return 0
    return 0


def _read(p):
    try:
        d = json.loads(p.read_text(encoding="utf8"))
    except (OSError, ValueError, RecursionError):
        return None
    return d if isinstance(d, dict) else None


def _fetch(force=False):
    try:
        p = C._cache()
    except OSError:
        p = None                       # no cache, the live list is still asked
    try:
        if p is not None and not force and _time.time() - p.stat().st_mtime < C.FRESH_SECONDS:
            d = _read(p)
            if d is not None:
                return d
    except OSError:
        pass
    try:
        raw = net.fetch_text(C.FEED_URL).decode("utf8")
        data = json.loads(raw)
        if not isinstance(data, dict):
            raise ValueError("not an object")
        if p is not None:
            try:
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text(raw, encoding="utf8")
            except OSError:
                pass
        return data
    except Exception:
        d = _read(p) if p is not None else None
        return d if d is not None else {}


def _cached():
    try:
        p = C._cache()
    except OSError:
        return {}
    try:
        stamp = p.stat().st_mtime_ns
    except OSError:
        return {}
    if C._CACHED is not None and C._CACHED[0] == stamp:
        return C._CACHED[1]
    data = _read(p)
    if data is None:
        return {}
    C._CACHED = (stamp, data)
    return data


def _advice(entry, route="", driver=""):
    if not entry:
        return []
    out = []
    routes = entry.get("routes") or {}
    total = sum((_cnt(r.get("worked", 0)) + _cnt(r.get("failed", 0)))
                for r in routes.values() if isinstance(r, dict))
    if total < C.MIN_REPORTS:
        return []
    ranked = sorted(((name, _cnt(r.get("worked", 0)), _cnt(r.get("failed", 0)))
                     for name, r in routes.items() if isinstance(r, dict)),
                    key=lambda x: (x[1], -x[2]), reverse=True)
    best = ranked[0] if ranked else None
    if best and best[1]:
        out.append(f"{total} reports for this game. "
                   f"The {C.route_name(best[0])} route worked in {best[1]} of them"
                   + (f" and failed in {best[2]}" if best[2] else "") + ".")
    else:
        out.append(f"{total} reports for this game, and no route is "
                   f"reported working.")
    if route and route in routes:
        mine = routes[route]
        w, f = _cnt(mine.get("worked", 0)), _cnt(mine.get("failed", 0))
        if f and not w:
            out.append(f"The route chosen here ({C.route_name(route)}) failed in all "
                       f"{f} of its reports.")
        elif best and best[0] != route and best[1] > (w or 0):
            out.append(f"The route chosen here ({C.route_name(route)}) worked in "
                       f"{w} of its reports.")
    bad = (entry.get("drivers") or {}).get(driver or "")
    if isinstance(bad, dict):
        w, f = _cnt(bad.get("worked", 0)), _cnt(bad.get("failed", 0))
        if f >= C.MIN_REPORTS and f > w * 2:
            allf = sum(int(_cnt((r or {}).get("failed", 0)) or 0)
                       for r in routes.values() if isinstance(r, dict))
            out.append(f"{f} of the {allf} failures reported here were on "
                       f"driver {driver}."
                       if allf >= f else
                       f"{f} failures reported here were on driver {driver}.")
    return out


def _measured_note(entry, route=""):
    rows = (entry or {}).get("measured") or {}
    if not isinstance(rows, dict):
        return ""

    def count(row):
        n = row.get("n") if isinstance(row, dict) else None
        if isinstance(n, float) and not math.isfinite(n):
            return 0
        return int(n) if isinstance(n, (int, float)) and not isinstance(n, bool) else 0
    if route and isinstance(rows.get(route), dict):
        pick = (route, rows[route])
    else:
        ranked = sorted(((n, r) for n, r in rows.items() if isinstance(r, dict)),
                        key=lambda x: count(x[1]), reverse=True)
        pick = ranked[0] if ranked else None
    if not pick:
        return ""
    name, row = pick
    n, res = count(row), row.get("res")
    if isinstance(res, float) and not math.isfinite(res):
        return ""
    if n < C.MIN_MEASURED or not isinstance(res, (int, float)) or not res:
        return ""
    line = (f"{n} shared results where this game worked on the {name} "
            f"route say what they ran at: a {int(res)}% work area")

    def number(key):
        v = row.get(key)
        return (float(v) if isinstance(v, (int, float)) and not isinstance(v, bool) and v
                and math.isfinite(v) else None)
    ms, fps = number("ms"), number("fps")
    if ms and name == "feeder":
        line += (f". The model and the feed together cost about {ms:.1f} ms "
                 f"a frame there")
    elif ms:
        line += f". The model cost about {ms:.1f} ms a frame there"
    if fps:
        line += f", at around {fps:.0f} fps"
    return line + "."


def _totals(data):
    out = {"routes": {}, "drivers": {}, "games": 0, "reports": 0}
    for entry in (data.get("games") or {}).values():
        if not isinstance(entry, dict):
            continue
        out["games"] += 1
        for kind in ("routes", "drivers"):
            for name, r in (entry.get(kind) or {}).items():
                if not isinstance(r, dict):
                    continue
                got = out[kind].setdefault(name, {"worked": 0, "failed": 0})
                got["worked"] += int(_cnt(r.get("worked", 0)) or 0)
                got["failed"] += int(_cnt(r.get("failed", 0)) or 0)
    out["reports"] = sum(r["worked"] + r["failed"] for r in out["routes"].values())
    return out


def _rate(counts):
    w = int(_cnt((counts or {}).get("worked", 0)) or 0)
    f = int(_cnt((counts or {}).get("failed", 0)) or 0)
    return w, w + f


def _confidence(worked, tried):
    if tried <= 0:
        return 0.0
    worked = max(0, min(int(worked), int(tried)))
    tried = int(tried)
    try:
        float(tried)
        float(4 * tried * tried)
    except OverflowError:
        return 0.0
    z = 1.96
    phat = worked / tried
    denom = 1 + z * z / tried
    centre = phat + z * z / (2 * tried)
    spread = z * ((phat * (1 - phat) / tried + z * z / (4 * tried * tried)) ** 0.5)
    return max(0.0, (centre - spread) / denom)


_FIX = {"fetch": _fetch, "cached": _cached, "advice": _advice, "measured_note": _measured_note,
        "totals": _totals, "rate": _rate, "confidence": _confidence}


@contextlib.contextmanager
def _twin():
    for k, f in _FIX.items():
        setattr(C, k, f)
    try:
        yield
    finally:
        for k, f in _ORIG.items():
            setattr(C, k, f)


def py_fixed(req):
    op = req.get("op")
    with _twin():
        ans = py_answer(req)
    return {"id": "community-fetch" if op in ("fetch", "cached", "cached_twice") else "community-counts",
            "ans": ans}


def FIXED(base):
    out = []
    for entry in ({"routes": {"feeder": {"worked": "3", "failed": "2"}}},
                  {"routes": {"feeder": {"worked": 3, "failed": 2}, "dlss": {"worked": None, "failed": 1}}}):
        req = {"op": "advice", "entry": json.dumps(entry), "route": "", "driver": ""}
        a, tw = py_answer(req), py_fixed(req)["ans"]
        assert "err" in a and "ok" in tw, (a, tw)
        out.append({"id": "community-counts", "req": req, "py": a, "rs": tw})
    return out
