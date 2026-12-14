r"""core/components.py against the port: the record readers, the version
key, every branch of check() over hand-made records (and the game folders'
own records, read only), files_gone, stale_counts and summary.

The resolvers are a table on both sides: {name: {"v": json text} |
{"exc": [cls, msg]}}, "rhi" for rhi_catalog; the driver version is handed
in. The calls each side made are compared too (the per-run cache).
"""
from __future__ import annotations

import builtins
import json
from pathlib import Path

from core import amdnr, components, gpu, log, net, optiscaler, sources

from .net import setup


def _jv(t):
    return json.loads(t) if isinstance(t, str) else None


def _shown(v):
    return v if isinstance(v, str) else {"repr": repr(v)}


def py_answer(req: dict):
    setup(req)
    logged, calls = [], []
    tbl = req.get("src") or {}

    def one(name):
        calls.append(name)
        e = tbl.get(name)
        if e is None:
            raise RuntimeError("not in the table")
        if "exc" in e:
            raise getattr(builtins, e["exc"][0])(e["exc"][1])
        return _jv(e.get("v"))

    saved = dict(rr=sources.resolve_reshade, ro=optiscaler.resolve, rb=sources.resolve_bridge,
                 ru=sources.resolve_upstream, rs=sources.resolve_standalone, rl=sources.resolve_uplift,
                 rf=sources.resolve_feeder, rx=sources.resolve_remix_runtime, rc=sources.rhi_catalog,
                 dv=gpu.driver_version, lw=log.write, le=log.exception, am=amdnr.resolve)
    sources.resolve_reshade = lambda: (one("reshade"), "")
    optiscaler.resolve = lambda build="": (one("optiscaler"), "")
    sources.resolve_bridge = lambda: (one("bridge"), "")
    sources.resolve_upstream = lambda: (one("upstream"), "")
    sources.resolve_standalone = lambda: (one("standalone"), {})
    sources.resolve_uplift = lambda: (one("uplift"), "", "")
    sources.resolve_feeder = lambda prerelease=False, tag="": (one("feeder"), {})
    sources.resolve_remix_runtime = lambda: (one("remix_runtime"), {})
    sources.rhi_catalog = lambda force=False: one("rhi")
    amdnr.resolve = lambda bits: (one("dlssnr-amd"), "", "", "")
    gpu.driver_version = lambda: req.get("driver") or ""
    log.write = lambda text, level="info": logged.append([level, text])
    log.exception = lambda where, exc=None: logged.append(["ERROR", f"{where}\n{type(exc).__name__}"])
    components._LATEST.clear()
    root = Path(req.get("root") or "")
    try:
        op = req["op"]
        if op == "check":
            items = components.check(root)
            out = {"ok": {"items": [[i.name, _shown(i.installed), _shown(i.latest), i.outdated, i.note]
                                    for i in items], "summary": components.summary(items)}}
        elif op == "files_gone":
            out = {"ok": components.files_gone(root, _jv(req["man"]))}
        elif op == "proxy_gone":
            out = {"ok": components._proxy_gone(root, _jv(req["man"]))}
        elif op == "key":
            out = {"ok": [str(n) for n in components._key(_jv(req["v"]))]}
        elif op == "before_191":
            out = {"ok": components._before_191(_jv(req["v"]))}
        elif op == "latest":
            got = []
            for n in req["names"]:
                try:
                    got.append({"ok": _shown(components._latest(n))})
                except Exception as e:
                    got.append({"err": type(e).__name__, "msg": str(e)})
            out = {"ok": got}
        elif op == "stale":
            out = {"ok": [list(kv) for kv in components.stale_counts([Path(r) for r in req["roots"]]).items()]}
        else:
            raise KeyError(op)
    except Exception as e:
        out = {"err": type(e).__name__}
    finally:
        (sources.resolve_reshade, optiscaler.resolve, sources.resolve_bridge, sources.resolve_upstream,
         sources.resolve_standalone, sources.resolve_uplift, sources.resolve_feeder,
         sources.resolve_remix_runtime, sources.rhi_catalog, gpu.driver_version, log.write,
         log.exception, amdnr.resolve) = saved.values()
        components._LATEST.clear()
    out["log"] = logged
    out["calls"] = calls
    return out


def V(x):
    return {"v": json.dumps(x)}


NAMES = ["reshade", "optiscaler", "bridge", "upstream", "standalone", "uplift", "feeder", "remix_runtime",
         "dlssnr-amd"]
RHI = ["renodx", "renodx_sf", "dlssnr", "dlss", "dlssg", "dlssd"]


def _rhi(labels):
    return {f: [{"label": l, "url": "u"} for l in labels] for f in RHI}


SRCS = {
    "current": {**{n: V("6.1.0") for n in NAMES}, "feeder": V("v0.15.1"), "rhi": V(_rhi(["4.70", "4.55"]))},
    "newer": {**{n: V("7.0.0") for n in NAMES}, "feeder": V("v1.16.0-beta.5"),
              "rhi": V(_rhi(["310.9.1 (NVIDIA SDK)", "1"]))},
    "odd": {"reshade": V(""), "optiscaler": V("latest"), "bridge": V(None), "upstream": V(5),
            "standalone": V(["v1"]), "uplift": V("v\u0663.\u0661"), "feeder": V("v0.16.0"),
            "remix_runtime": V("1.2.3.4.5.6"),
            "rhi": V({"renodx": [], "dlss": [{"label": 7}], "dlssg": [{"nolabel": 1}], "dlssd": "x",
                      "renodx_sf": [{"label": "4.60-SF-v2"}], "dlssnr": [{"label": "310.10"}]})},
    "down": {**{n: {"exc": ["RuntimeError", f"{n} is down"]} for n in NAMES},
             "rhi": {"exc": ["TimeoutError", "timed out"]}, "optiscaler": {"exc": ["ValueError", "bad \u00e9"]}},
    "rhi-shapes": {**{n: V("1") for n in NAMES}, "rhi": V([1, 2])},
    "rhi-none": {**{n: V("1") for n in NAMES}, "rhi": V(None)},
    "rhi-dictent": {**{n: V("1") for n in NAMES}, "rhi": V({f: {"a": 1} for f in RHI})},
    "empty": {},
}

ALL = {n: "6.0.0" for n in NAMES + RHI}

MANS = [
    {"components": ALL},
    {"components": {**ALL, "feeder": "v0.15.1"}},
    {"components": {**ALL, "feeder": "own:abcdef012345", "reshade": "own:0", "dlssnr": "own:1", "optiscaler": "own:x"}},
    {"components": {"feeder_addon": "own:abc", "feeder": "own:", "reshade": "OWN:1"}},
    {"components": {"feeder": "v1.16.0-beta.5"}},
    {"components": {"feeder": "v1.16.0-beta.5"}, "feeder_tag": "v1.16.0-beta.5"},
    {"components": {"feeder": "v1.16.0-beta.5"}, "feeder_prerelease": True},
    {"components": {"feeder": "v0.16.0-RC1"}},
    {"components": {"feeder": "v0.14.0"}},
    {"components": {"feeder": 5}},
    {"components": {"optiscaler": "0.7.9"}, "proxy": "dxgi.dll"},
    {"components": {"optiscaler": "0.7.9"}, "proxy": "dxgi.dll", "complete": False},
    {"components": {"optiscaler": "0.7.9"}, "proxy": "present.dll", "files": ["present.dll", "gone.dll"]},
    {"components": {"optiscaler": "0.7.9"}, "proxy": "dxgi.dll", "files": ["dxgi.dll", "gone.dll"]},
    {"components": {"optiscaler": "nightly"}, "opti_build": "wilsjo2"},
    {"components": {"optiscaler": "nightly"}, "opti_build": "wilsjo2", "tool": "1.9.0"},
    {"components": {"optiscaler": "nightly"}, "opti_build": "wilsjo2", "tool": "1.9.1"},
    {"components": {"optiscaler": "nightly"}, "opti_build": "wilsjo2", "tool": "v2.0.8"},
    {"components": {"optiscaler": "nightly"}, "opti_build": "wilsjo2", "tool": 5},
    {"components": {"optiscaler": "nightly"}, "opti_build": "wilsjo2", "tool": "abc"},
    {"components": {"optiscaler": "nightly"}, "opti_build": "y4my4my4m", "tool": "1.0"},
    {"components": {"optiscaler": "0.1"}, "opti_build": ["wilsjo2"]},
    {"components": {"renodx": "4.55"}},
    {"components": {"renodx": "4.50"}},
    {"components": {"renodx": "4.60"}, "api": "OpenGL"},
    {"components": {"renodx": "4.50"}, "api": "OpenGL"},
    {"components": {"renodx": "4.50"}, "api": None},
    {"components": {"dlssnr": "310.1", "dlss": "310.1", "dlssg": "latest", "dlssd": 3}},
    {"components": {"reshade": "6.1.0", "bridge": "v1.0-RTX40", "upstream": "310.8.SF-v2"}},
    {"components": {"remix_runtime": "1.2.3.4", "standalone": "v1", "uplift": "v1.0.0"}},
    {"components": {"dlssnr-amd": "v0.1.1m1"}, "path": "amd"}, {"components": {"dlssnr-amd": "6.1.0", "reshade": "6.1.0"}},
    {"components": {"unknown_thing": "1.0", "\u00e9t\u00e9": "2"}},
    {"components": [1]},
    {"components": "x"},
    {"components": 5},
    {"components": {}, "notes": ["reshade version: 6.0.0", "bogus version: 1",
                                 "feeder version:   v0.14.0  ", 5, None, "x\nreshade version: 1"]},
    {"components": None, "notes": ["renodx version: 4.0\nmore", "\u0661 version: 1"]},
    {"notes": "reshade version: 1"},
    {"notes": 5},
    {"notes": None},
    {"notes": {"reshade version: 1": 1}},
    {"files": ["gone.dll", "a/b/c.addon64", "present.dll", "x.off.dll"]},
    {"files": ["gone.dll", "g2", "g3", "g4", "g5"], "complete": True},
    {"files": ["gone.dll"], "complete": False},
    {"files": ["gone.dll"], "complete": 0},
    {"files": ["gone.dll"], "notes": [net.ROLLED_BACK_NOTE]},
    {"files": ["gone.dll"], "notes": "xx rolled back: nothing of this install was left in the folder yy"},
    {"files": ["gone.dll"], "notes": 5},
    {"files": ["gone.dll"], "notes": {"a": 1}},
    {"files": ["ReShade.log", "x.INI", "y.cfg", "z.txt", "a.json", "b.md", "c.off", "d.dll.dlss5-autopilot-backup",
               "e.dlss5-off", "f.dlss5kur-yedek", "g.dlss5-installer-backup", "", "dir/", "dir\\", 5, None,
               ["x"], "switched.addon64", "\u00e9\u0130.dll", "nul\u0000.dll", "C:\\nowhere\\abs.dll",
               "../up.dll", "a:b.dll", "*.dll"]},
    {"files": "gone.dll"},
    {"files": {"gone.dll": 1}},
    {"components": {"reshade": "1"}, "files": ["gone.dll"]},
    {"components": {"optiscaler": "1"}, "proxy": ["a"], "files": ["gone.dll"]},
    {"components": {"optiscaler": "1"}, "proxy": "sub\\dxgi.dll", "files": ["sub\\dxgi.dll", "gone.dll"]},
    {},
]

RAWS = ["", "[1]", "null", "5", "\"s\"", "{bad", "\ufeff{}", "[" * 5000, "{\"components\": {\"reshade\": \"1\"}}x"]


def requests(base: Path, games: list[Path]):
    n = 0

    def d():
        nonlocal n
        n += 1
        return str(base / f"r{n}")

    present = [{"path": "g/present.dll", "text": "x"}, {"path": "g/switched.addon64.off", "text": "x"},
               {"path": "g/a/b/c.addon64", "text": "x"}, {"path": "g/x.off.dll", "dir": True}]
    drivers = ["620.10", "600.00", "", "abc", "616.64"]
    for i, man in enumerate(MANS):
        setup_ = present + [{"path": "g/dlss5-autopilot.json", "text": json.dumps(man)}]
        for sname, src in SRCS.items():
            for drv in (drivers if "renodx" in str(man) else drivers[1:2]):
                dd = d()
                yield {"op": "check", "dir": dd, "root": dd + "/g", "setup": setup_, "src": src, "driver": drv}
        dd = d()
        yield {"op": "files_gone", "dir": dd, "root": dd + "/g", "setup": present, "man": json.dumps(man)}
        yield {"op": "proxy_gone", "dir": dd, "root": dd + "/g", "setup": present, "man": json.dumps(man)}
    for man in ["[1]", "null", "5", "\"x\"", "{}", "[]"]:
        dd = d()
        yield {"op": "files_gone", "dir": dd, "root": dd + "/g", "setup": present, "man": man}
        yield {"op": "proxy_gone", "dir": dd, "root": dd + "/g", "setup": present, "man": man}
    # the record itself: names, raw texts, encodings
    for name in ("dlss5-autopilot.json", "dlss5kur-kurulum.json", "dlss5-installer.json"):
        dd = d()
        yield {"op": "check", "dir": dd, "root": dd + "/g", "src": SRCS["newer"],
               "setup": [{"path": f"g/{name}", "text": json.dumps({"components": {"reshade": "1.0"}})}]}
    for raw in RAWS:
        dd = d()
        yield {"op": "check", "dir": dd, "root": dd + "/g", "src": SRCS["newer"],
               "setup": [{"path": "g/dlss5-autopilot.json", "text": raw}]}
    for hx in ("fffe7b007d00", "7b22636f6d706f6e656e7473223a7b2272657368616465223a2231ff227d7d",
               "efbbbf7b7d"):
        dd = d()
        yield {"op": "check", "dir": dd, "root": dd + "/g", "src": SRCS["newer"],
               "setup": [{"path": "g/dlss5-autopilot.json", "hex": hx}]}
    dd = d()
    yield {"op": "check", "dir": dd, "root": dd + "/g", "src": SRCS["newer"],
           "setup": [{"path": "g/dlss5-autopilot.json", "dir": True},
                     {"path": "g/dlss5-installer.json", "text": json.dumps({"components": {"reshade": "1"}})}]}
    for root in ("", "C:\\definitely\\not\\here", str(base / "nothing")):
        yield {"op": "check", "root": root, "src": SRCS["newer"]}
    # the version key and the 1.9.1 test
    for v in ["", None, "1.2.3", "v1.2.3.4.5", "310.8.0-RTX40", "a1b22c333", "\u0663\u0661.2", 5, 0, [1], True,
              False, 1.5, "99999999999999999999999.1", "x", "1..2", "-1.2"]:
        yield {"op": "key", "v": json.dumps(v)}
        yield {"op": "before_191", "v": json.dumps(v)}
    # the cache: the same name twice, an error is not cached
    for sname, src in SRCS.items():
        yield {"op": "latest", "src": src, "names": NAMES + RHI + NAMES + RHI + ["nope", ""]}
    # a library
    roots = []
    for man in MANS[:12] + MANS[38:40]:
        dd = d()
        roots.append(dd + "/g")
        yield {"op": "check", "dir": dd, "root": dd + "/g", "src": SRCS["newer"],
               "setup": present + [{"path": "g/dlss5-autopilot.json", "text": json.dumps(man)}]}
    for sname in ("newer", "current", "down"):
        yield {"op": "stale", "src": SRCS[sname], "roots": roots + ["C:\\nope", str(base)], "driver": "620.0"}
    # this machine's games: their own records, read only
    for g in games:
        for sname in ("newer", "current", "odd"):
            yield {"op": "check", "root": str(g), "src": SRCS[sname], "driver": "620.10"}
    if games:
        yield {"op": "stale", "src": SRCS["newer"], "roots": [str(g) for g in games]}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
# components-record: core/'s own check() with the fix as a text edit, and
# _read() answering {} for a record that is not a dict or is too deep.
import contextlib  # noqa: E402
import inspect  # noqa: E402
import textwrap  # noqa: E402

_EDITS = [
    ('have: dict = man.get("components") or {}',
     'have = man.get("components") or {}\n    have = have if isinstance(have, dict) else {}'),
    ('for note in man.get("notes", []):',
     'for note in (lambda v: v if isinstance(v, list) else [])(man.get("notes", [])):'),
]
_GONE_EDITS = [
    ('if net.ROLLED_BACK_NOTE in (man.get("notes") or []):',
     'if net.ROLLED_BACK_NOTE in (lambda v: v if isinstance(v, list) else [])(man.get("notes") or []):'),
]
_TWIN = {}


def _fixed_read(root):
    try:
        v = _OLD_READ(root)
    except RecursionError:
        return {}
    return v if isinstance(v, dict) else {}


_OLD_READ = components._read


@contextlib.contextmanager
def _twin():
    if not _TWIN:
        src = textwrap.dedent(inspect.getsource(components.check))
        for a, b in _EDITS:
            assert src.count(a) == 1, a
            src = src.replace(a, b)
        ns = {}
        exec(compile(src, "<twin check>", "exec"), components.__dict__, ns)
        _TWIN["check"] = ns["check"]
        src = textwrap.dedent(inspect.getsource(components.files_gone))
        for a, b in _GONE_EDITS:
            assert src.count(a) == 1, a
            src = src.replace(a, b)
        ns = {}
        exec(compile(src, "<twin files_gone>", "exec"), components.__dict__, ns)
        _TWIN["files_gone"] = ns["files_gone"]
    old = (components.check, components._read, components.files_gone)
    components.check, components._read, components.files_gone = _TWIN["check"], _fixed_read, _TWIN["files_gone"]
    try:
        yield
    finally:
        components.check, components._read, components.files_gone = old


def py_fixed(req):
    with _twin():
        ans = py_answer(req)
    return {"id": "components-record", "ans": ans}


def FIXED(base):
    out = []
    for i, (text, err) in enumerate((("[1]", "AttributeError"), ("null", "AttributeError"),
                                     ('{"components": [1]}', "AttributeError"),
                                     ('{"notes": 5}', "TypeError"), ("[" * 5000, "RecursionError"))):
        dd = str(base / f"fix{i}")
        req = {"op": "check", "dir": dd, "root": dd + "/g",
               "setup": [{"path": "g/" + components.MANIFEST, "text": text}], "src": {}, "driver": ""}
        py = py_answer(req)
        assert py.get("err") == err, (text, py)
        rs = {k: v for k, v in py.items() if k != "err"}
        out.append({"id": "components-record", "req": req, "py": py,
                    "rs": {"ok": {"items": [], "summary": "nothing recorded to check"}, **rs}})
    return out
