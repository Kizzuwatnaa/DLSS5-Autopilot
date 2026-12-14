r"""core/profiles.py against the port: safe file names, the profile list
over hand-edited and hostile files (wrong JSON types, BOM, UTF-16, bytes
that are not UTF-8, deep nesting, folders and odd extensions, built-in
names), save's exact bytes (read-only, hidden, a file where the folder
goes, a lone surrogate), load/from_dict's coercion of every field type,
delete, apply and describe over every dial.

Every question runs in its own side folder; profiles.DIR is "pdir" in it.
Options and names travel as JSON text so NaN, huge ints and lone
surrogates arrive as Python reads them.
"""
from __future__ import annotations

import json
import math
from dataclasses import fields
from datetime import datetime, timezone
from pathlib import Path

from core import profiles
from core.installer import Options

from .games import mark, side_answer


class _FixedNow(datetime):
    @classmethod
    def now(cls, tz=None):
        return datetime(2026, 1, 2, 3, 4, 5, tzinfo=timezone.utc)


profiles.datetime = _FixedNow


def _out(v):
    if v is None or isinstance(v, bool):
        return v
    if isinstance(v, int):
        return v if -2**63 <= v < 2**63 else str(v)
    if isinstance(v, float):
        return v if math.isfinite(v) else repr(v)
    if isinstance(v, str):
        return mark(v)
    if isinstance(v, (list, tuple)):
        return [_out(x) for x in v]
    if isinstance(v, dict):
        return {mark(str(k)): _out(x) for k, x in v.items()}
    return repr(v)


def _opt_json(o: Options) -> dict:
    d = {}
    for f in fields(Options):
        v = getattr(o, f.name)
        if f.name == "provider":
            d[f.name] = str(v)
        elif f.name == "renodx_local":
            d[f.name] = mark(str(v)) if v is not None else None
        else:
            d[f.name] = _out(v)
    return d


def _opt_of(text: str) -> Options:
    kw = json.loads(text or "{}")
    if kw.get("renodx_local") is not None:
        kw["renodx_local"] = Path(kw["renodx_local"])
    return Options(**kw)


def _err(e: BaseException) -> dict:
    if type(e) is ValueError:
        return {"err": "ValueError", "msg": mark(str(e))}
    return {"err": type(e).__name__}


def _one(req: dict):
    op = req["op"]
    name = json.loads(req.get("name", '""'))
    try:
        if op == "is_builtin":
            r = profiles.is_builtin(name)
        elif op == "safe_name":
            r = profiles._safe_name(name)
        elif op == "path":
            r = mark(str(profiles._path(name)))
        elif op == "fields":
            r = list(profiles.FIELDS)
        elif op == "list":
            r = [mark(x) for x in profiles.list_profiles()]
        elif op == "save":
            r = mark(str(profiles.save(name, _opt_of(req.get("opt", "")))))
        elif op == "load":
            r = _opt_json(profiles.load(name))
        elif op == "delete":
            r = profiles.delete(name)
        elif op == "apply":
            r = _opt_json(profiles.apply(_opt_of(req.get("base", "")), _opt_of(req.get("opt", ""))))
        elif op == "describe":
            r = [mark(x) for x in profiles.describe(_opt_of(req.get("opt", "")))]
        elif op == "from_dict":
            data = json.loads(req.get("data", "{}"))
            r = _opt_json(profiles._from_dict(data if isinstance(data, dict) else {}))
        elif op == "steps":
            r = [_one(s) for s in req["steps"]]
        else:
            raise KeyError(op)
    except Exception as e:      # an uncaught exception is an answer too
        return _err(e)
    return {"ok": r}


def py_answer(req: dict):
    def answer(r):
        old = profiles.DIR
        profiles.DIR = Path(r["pdir"])
        try:
            return _one(r)
        finally:
            profiles.DIR = old
    return side_answer(req, answer)


# ------------------------------------------------------------- fixtures

def _n(s: str) -> str:
    return json.dumps(s)


NAMES = ["", " ", "Quality", "quality", "Balanced", "Performance", " Quality", "My Game", "  a  ",
         "a/b\\c:d*e?f", "...", "___", "__a__b__", "x" * 100, "\u00f6zel", "a.b", "con", "\u0130",
         "\udc80x", "\t\u3000x\u3000", "a--b", "a_ _b", "\u2028", "a . b", " .x. ", "-", "a\x00b",
         "\U0001F600 smile", "a" * 59 + "\u00e9b", "tab\there", "_.a._"]

ROUTES = ["feeder", "native", "optiscaler", "bridge", "renodx", "upstream", "standalone", "remix",
          "uplift", "amd", "foveated", "Feeder", "", "nope"]

# one hand-edited value per field type, as JSON text
VALUES = ["null", "true", "false", "0", "1", "-1", "3", "1.9", "-2.5", "1e400", "-1e400", "NaN",
          "123456789012345678901234567890", "\"\"", "\" 7 \"", "\"x\"", "\"3\"", "\"1_0\"", "\"\\u0663\"",
          "[]", "[1, \"a\"]", "{}", "{\"a\": null}", "1e16", "\"\\udc80\"", "0.0", "1.0"]

FEEDS = ["{}", '{"work_resolution": 85}', '{"work_resolution": "70"}', '{"work_resolution": 85.9}',
         '{"work_resolution": null}', '{"work_resolution": "x"}', '{"work_resolution": NaN}',
         '{"work_resolution": Infinity}', '{"work_resolution": [1]}', '{"work_resolution": true}',
         '{"preset": 5}', '{"preset": 12}', '{"preset": 7}', '{"preset": 0}', '{"preset": null}',
         '{"preset": ""}', '{"preset": "11"}', '{"preset": "x"}', '{"preset": 1e30}', '{"preset": 99999999999999999999999}',
         '{"hdr": -1}', '{"hdr": 0}', '{"hdr": 1}', '{"hdr": 2}', '{"hdr": null}', '{"hdr": "1"}', '{"hdr": 1.5}',
         '{"depth_inverted": 0}', '{"depth_inverted": 1}', '{"depth_inverted": -1}', '{"depth_inverted": 7}',
         '{"depth_inverted": "q"}', '{"work_resolution": 100, "preset": 13, "hdr": 1, "depth_inverted": 0}',
         "[]", '"x"', "5", "null"]

NRS = ["{}", '{"WorkingScale": 1.0}', '{"WorkingScale": 0.75}', '{"WorkingScale": 0.285}', '{"WorkingScale": 0.005}',
       '{"WorkingScale": 0.015}', '{"WorkingScale": "0.5"}', '{"WorkingScale": " 1_0 "}', '{"WorkingScale": "x"}',
       '{"WorkingScale": null}', '{"WorkingScale": NaN}', '{"WorkingScale": Infinity}', '{"WorkingScale": 1e307}',
       '{"WorkingScale": 1e400}', '{"WorkingScale": [1]}', '{"WorkingScale": true}', '{"WorkingScale": 1e30}',
       '{"WorkingScale": 123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890}',
       '{"Preset": 0}', '{"Preset": 1}', '{"Preset": 3}', '{"Preset": 4}', '{"Preset": 2.7}', '{"Preset": "2"}',
       '{"Preset": "x"}', '{"Preset": [1]}', '{"Preset": true}', '{"Preset": 2.5}', '{"Preset": null}',
       '{"Preset": NaN}', '{"Preset": "\\udc80"}',
       '{"Style": 1}', '{"Style": 2}', '{"Style": 5}', '{"Style": "1"}', '{"Style": 1.5}', '{"Style": {"a": 1}}',
       '{"Passes": 1}', '{"Passes": 2}', '{"Passes": 3.9}', '{"Passes": "4"}', '{"Passes": true}', '{"Passes": NaN}',
       '{"Passes": Infinity}', '{"Passes": null}', '{"Passes": 1e30}',
       '{"WorkingScale": 0.5, "Preset": 2, "Style": 1, "Passes": 2}', "[]", "7"]

OPTS = [
    {}, {"path": "native"}, {"path": "optiscaler"}, {"provider": 2}, {"provider": 5}, {"provider": 99},
    {"provider": 0}, {"provider": 4}, {"provider": 1}, {"provider": -7},
    {"dlssnr": "310.5.0"}, {"dlssnr": ""}, {"dlss": "310.4"}, {"renodx": "x.addon64"}, {"renodx": ""},
    {"keep_game_dlss": False}, {"feeder_tag": "v2.0.0"}, {"feeder_prerelease": True},
    {"feeder_tag": "v1", "feeder_prerelease": True}, {"reshade_proxy": "dxgi.dll"},
    {"opti_proxy": "winmm.dll"}, {"opti_build": "wilsjo2"}, {"opti_build": "wilsjo2-mfg"},
    {"opti_build": "nightly"}, {"opti_build": "Janblade"}, {"dxvk": True}, {"feed_helper": True},
    {"dlssd": "x", "native_dlss": True, "renodx_local": "C:\\mods\\x.addon64", "ignore_gpu_mismatch": True,
     "fg": True, "mfg": True, "vr": True, "remix_swap": True, "own_fg": "a", "gpu_pref": False,
     "upscaler": "fsr"},
    {"path": "native", "provider": 4, "dlssnr": "a", "dlss": "b", "renodx": "c", "keep_game_dlss": False,
     "feeder_tag": "t", "reshade_proxy": "d3d11.dll", "opti_proxy": "dxgi.dll", "opti_build": "wilsjo2",
     "dxvk": True, "feed": {"work_resolution": 70}, "nr": {"WorkingScale": 0.5}},
    {"provider": 123456789012345678901234567890}, {"path": "\u00f6\udc80"},
    {"feed": {"\u00e9": 1, "work_resolution": 85}, "nr": {"x": [1, {"y": None}]}},
    # 3.0 dials a profile carries, and two it does not (vr_headset, nr_off)
    {"fps_cap": 60}, {"fps_cap": -5}, {"highlight_protect": True}, {"hud_untouched": True},
    {"highlight_protect": True, "highlight_strength": 40, "highlight_threshold": 90},
    {"look": {"LocalToneStrength": 50, "AutoMask": 1}, "fov": {"a": 1.5}},
    {"path": "foveated", "fov": {"x": [1]}, "fps_cap": 144, "hud_untouched": True},
    {"path": "amd", "vr_headset": True, "nr_off": True, "highlight_strength": 7},
]


def _side(base: Path, i: int) -> dict:
    return {"dir": str(base / f"q{i}"), "pdir": "{side}\\profiles"}


def requests(base: Path, games: list[Path]):
    n = [0]

    def q(op, files=(), attrs=(), pdir=None, **kw):
        n[0] += 1
        r = {"op": op, **_side(base, n[0]), "files": list(files), "attrs": list(attrs), **kw}
        if pdir is not None:
            r["pdir"] = pdir
        return r

    yield q("fields")
    for nm in NAMES:
        for op in ("is_builtin", "safe_name", "path", "load", "delete"):
            yield q(op, name=_n(nm))
        yield q("save", name=_n(nm), opt="{}")
        # a file is there under that name: load reads it, delete removes it
        safe = profiles._safe_name(nm) if "\x00" not in nm else "a_b"
        f = [[f"profiles/{safe}.json", json.dumps({"name": "n", "path": "native"}).encode().hex()]]
        yield q("load", f, name=_n(nm))
        yield q("delete", f, name=_n(nm))

    # --- the list over hand-edited and hostile files
    def J(o) -> str:
        return json.dumps(o).encode().hex()
    mixed = [
        ["profiles/alpha.json", J({"name": "Alpha"})],
        ["profiles/b2.json", J({"name": "alpha"})],
        ["profiles/dup.json", J({"name": "Alpha"})],
        ["profiles/noname.json", J({"path": "native"})],
        ["profiles/emptyname.json", J({"name": ""})],
        ["profiles/num.json", J({"name": 5})],
        ["profiles/zero.json", J({"name": 0})],
        ["profiles/true.json", J({"name": True})],
        ["profiles/dict.json", J({"name": {"a": 1, "b": [None, 1.5]}})],
        ["profiles/null.json", J({"name": None})],
        ["profiles/flt.json", b'{"name": 1e400}'.hex()],
        ["profiles/nan.json", b'{"name": NaN}'.hex()],
        ["profiles/big.json", b'{"name": 123456789012345678901234567890}'.hex()],
        ["profiles/list.json", J([1, 2])],
        ["profiles/str.json", J("x")],
        ["profiles/bad.json", b"{not json".hex()],
        ["profiles/empty.json", ""],
        ["profiles/bom.json", b"\xef\xbb\xbf{\"name\": \"Bom\"}".hex()],
        ["profiles/builtin.json", J({"name": "Quality"})],
        ["profiles/Quality.json", J({})],
        ["profiles/UPPER.JSON", J({"name": "Upper"})],
        ["profiles/keep.json.bak", J({"name": "Bak"})],
        ["profiles/.json", J({"name": "Dot"})],
        ["profiles/x.y.json", J({"name": "Zeta"})],
        ["profiles/zed.json", J({"name": "zed"})],
        ["profiles/e.json", J({"name": "\u00c9clair"})],
        ["profiles/e2.json", J({"name": "\u00e9clair"})],
        ["profiles/sur.json", b'{"name": "\\udc80a"}'.hex()],
        ["profiles/hi.json", J({"name": "\U0001F600"})],
        ["profiles/pua.json", J({"name": "\ue000"})],
        ["profiles/sigma.json", J({"name": "\u03a3A\u03a3"})],
        ["profiles/crlf.json", b'{\r\n "name": "Crlf"\r\n}'.hex()],
        ["profiles/folder.json/", ""],
        ["profiles/sub/inner.json", J({"name": "Inner"})],
        ["profiles/hidden.json", J({"name": "Hidden"})],
        ["profiles/ro.json", J({"name": "Ro"})],
    ]
    yield q("list", mixed, [["profiles/hidden.json", False, True], ["profiles/ro.json", True, False]])
    yield q("list")
    yield q("list", [["profiles/", ""]])
    yield q("list", [["profiles", "00"]])
    yield q("list", pdir="{side}\\nope\\deeper")
    for bad in (b"\xff\xfe{\x00}\x00", b"\x80", b'{"name": "a\xff"}', b"\xed\xa0\x80",
                b'{"name": ' + b"[" * 100000 + b"]" * 100000 + b"}", b"[" * 100000,
                b'{"name": "ok"}' + b" " * 2_000_000, b"\x00\x00\x00", "\u00e9".encode("utf-16")):
        yield q("list", [["profiles/a.json", J({"name": "A"})], ["profiles/z.json", bad.hex()]])

    # --- save: the bytes written
    for o in OPTS:
        yield q("save", name=_n("Mine"), opt=json.dumps(o))
    for nm in ("x", "\u00f6", "Quality", " Spaced ", "\udc80", "a" * 80):
        yield q("save", name=_n(nm), opt=json.dumps({"feed": {"work_resolution": 85}}))
    for feed in FEEDS[:12] + ['{"\\udc80": 1}', '{"a": "\\udc80"}']:
        yield q("save", name=_n("f"), opt='{"feed": ' + feed + "}")
    yield q("save", [["profiles/x.json", "00"]], [["profiles/x.json", True, False]], name=_n("x"), opt="{}")
    yield q("save", [["profiles/x.json", "00"]], [["profiles/x.json", False, True]], name=_n("x"), opt="{}")
    yield q("save", [["profiles/x.json/", ""]], name=_n("x"), opt="{}")
    yield q("save", [["profiles", "00"]], name=_n("x"), opt="{}")
    yield q("save", [["a", "00"]], pdir="{side}\\a\\profiles", name=_n("x"), opt="{}")
    yield q("save", pdir="{side}\\new\\deep\\profiles", name=_n("x"), opt="{}")

    # --- load / from_dict: every field, every type
    fieldnames = list(profiles.FIELDS) + ["dlssd", "native_dlss", "renodx_local", "ignore_gpu_mismatch",
                                          "unknown", "fg"]
    datas = ["{}"]
    for f in fieldnames:
        for v in VALUES:
            datas.append('{"' + f + '": ' + v + "}")
    for r in ROUTES:
        datas.append('{"path": ' + json.dumps(r) + "}")
    for feed in FEEDS:
        datas.append('{"feed": ' + feed + ', "nr": ' + feed + "}")
    datas += ['{"path": "nope", "provider": "x"}', '{"provider": "x", "path": "nope"}',
              '{"path": 5}', '{"path": null}', '{"path": "native", "path": "nope"}',
              '{"name": "x", "saved": 1, "app_version": null, "path": "bridge", "provider": 4}']
    for d in datas:
        yield q("from_dict", data=d)
        yield q("load", [["profiles/p.json", d.encode().hex()]], name=_n("p"))
    for bad in (b"", b" ", b"{", b"[1, 2]", b'"str"', b"5", b"null", b"\xef\xbb\xbf{}",
                b"\xef\xbb\xbf", b"{\"a\": 1,}", b"{}\n{}", b"\n\n  x", b"\r\n\r\n x", b"{\"a\"\r\n: }",
                b"\xff\xfe{\x00}\x00", b"\x80{}", b"[" * 100000, b"{\"a\": " * 50000, "{\"\u00e9\": x}".encode(),
                b"{}" + b" " * 3_000_000, b"\x00{}", b"{\"path\": \"native\"}\x00"):
        yield q("load", [["profiles/p.json", bad.hex()]], name=_n("p"))
    yield q("load", [["profiles/p.json/", ""]], name=_n("p"))
    yield q("load", [["profiles/p.json", J({"path": "native"})]], [["profiles/p.json", True, True]], name=_n("p"))
    for b in ("Quality", "Balanced", "Performance"):
        yield q("load", [["profiles/" + b + ".json", J({"path": "native"})]], name=_n(b))

    # --- delete
    yield q("delete", [["profiles/x.json", "00"]], [["profiles/x.json", True, False]], name=_n("x"))
    yield q("delete", [["profiles/x.json/", ""]], name=_n("x"))
    yield q("delete", [["profiles/x.json/f", "00"]], name=_n("x"))
    yield q("delete", pdir="{side}\\nope", name=_n("x"))
    yield q("delete", [["profiles/X.JSON", "00"]], name=_n("x"))

    # --- describe and apply
    for o in OPTS:
        yield q("describe", opt=json.dumps(o))
    for feed in FEEDS:
        for path in ("feeder", "native"):
            yield q("describe", opt='{"path": "' + path + '", "feed": ' + feed + "}")
    for nr in NRS:
        yield q("describe", opt='{"nr": ' + nr + "}")
    for b in ("Quality", "Balanced", "Performance"):
        yield q("steps", steps=[{"op": "load", "name": _n(b)}])
    base_opt = json.dumps({"native_dlss": True, "renodx_local": "C:\\m\\r.addon64", "ignore_gpu_mismatch": True,
                           "dlssd": "310", "upscaler": "xess", "fg": True, "own_fg": "x", "gpu_pref": False,
                           "path": "bridge", "provider": 0, "feed": {"a": 1}})
    for o in OPTS:
        yield q("apply", base=base_opt, opt=json.dumps(o))
        yield q("apply", base=json.dumps(o), opt=base_opt)

    # --- round trips
    for o in OPTS:
        yield q("steps", steps=[{"op": "save", "name": _n("Round"), "opt": json.dumps(o)},
                                {"op": "list"}, {"op": "load", "name": _n("Round")},
                                {"op": "load", "name": _n("round")}, {"op": "delete", "name": _n("ROUND")},
                                {"op": "list"}, {"op": "load", "name": _n("Round")}])
    yield q("steps", steps=[{"op": "save", "name": _n("a/b"), "opt": "{}"},
                            {"op": "save", "name": _n("a:b"), "opt": '{"dxvk": true}'},
                            {"op": "list"}, {"op": "load", "name": _n("a?b")},
                            {"op": "save", "name": _n("zz"), "opt": '{"path": "native"}'},
                            {"op": "save", "name": _n("\u00e9t\u00e9"), "opt": "{}"},
                            {"op": "list"}, {"op": "delete", "name": _n("a_b")}, {"op": "list"}])


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
import contextlib  # noqa: E402

from core import dlss, feedcfg, optiscaler, reshade_ini  # noqa: E402


def _fixed_list():
    names = []
    try:
        for p in sorted(profiles.DIR.glob("*.json")):
            try:
                data = json.loads(p.read_text(encoding="utf8"))
                n = str(data.get("name") or p.stem)
            except (OSError, ValueError, AttributeError, RecursionError):
                n = p.stem
            if n not in names and not profiles.is_builtin(n):
                names.append(n)
    except OSError:
        pass
    return list(profiles.BUILTINS) + sorted(names, key=str.lower)


def _fixed_load(name):
    if profiles.is_builtin(name):
        return Options(**{k: dict(v) for k, v in profiles.BUILTINS[name].items()})
    p = profiles._path(name)
    try:
        data = json.loads(p.read_text(encoding="utf8"))
    except OSError:
        raise ValueError(f"No profile named '{name}'.")
    except (ValueError, RecursionError) as e:
        raise ValueError(f"Profile '{name}' is not valid JSON: {e}")
    if not isinstance(data, dict):
        raise ValueError(f"Profile '{name}' does not hold settings.")
    return profiles._from_dict(data)


_OLD_FROM = profiles._from_dict


def _fixed_from(data):
    d = dict(data)
    if "provider" in d:
        try:
            int(d["provider"])
        except (TypeError, ValueError, OverflowError):
            del d["provider"]
    return _OLD_FROM(d)


def _num(f, v):
    try:
        return f(v)
    except (TypeError, ValueError, OverflowError):
        return None


def _fixed_describe(opt):
    out = [f"route {opt.path}"]
    if opt.path in (dlss.FEEDER,):
        label = reshade_ini.PROVIDERS.get(opt.provider, ("?",))[0]
        out.append(f"provider {opt.provider} ({label.split(' (')[0]})")
    feed = opt.feed if isinstance(opt.feed, dict) else {}
    nr = opt.nr if isinstance(opt.nr, dict) else {}
    wr = feed.get("work_resolution")
    if wr is not None and _num(int, wr) is not None:
        out.append(f"work resolution {int(wr)}%")
    pr = _num(int, feed.get("preset", 0) or 0) or 0
    if pr:
        out.append(f"feed preset {feedcfg.PRESETS.get(pr, pr)}".split(" (")[0])
    hd = _num(int, feed.get("hdr", -1))
    hd = -1 if hd is None else hd
    if hd != -1:
        out.append(f"hdr {feedcfg.HDR.get(hd, hd)}")
    di = _num(int, feed.get("depth_inverted", -1))
    di = -1 if di is None else di
    if di != -1:
        out.append(f"depth {feedcfg.DEPTH.get(di, di)}")
    ws = nr.get("WorkingScale")
    if ws is not None:
        n = _num(lambda x: int(round(float(x) * 100)), ws)
        if n is not None:
            out.append(f"model resolution {n}%")
    pr = nr.get("Preset")
    if pr and _num(int, pr) is not None:
        out.append(f"model preset {optiscaler.NR_PRESETS.get(int(pr), pr)}")
    st = nr.get("Style")
    if st and _num(int, st) is not None:
        out.append(f"style {optiscaler.NR_STYLES.get(int(st), st)}")
    ps = nr.get("Passes")
    if isinstance(ps, (int, float)) and _num(int, ps) is not None and int(ps) > 1:
        out.append(f"model passes {int(ps)}x")
    rest = profiles.describe(Options(path=opt.path, keep_game_dlss=opt.keep_game_dlss,
                                     dlssnr=opt.dlssnr, dlss=opt.dlss, renodx=opt.renodx,
                                     feeder_tag=opt.feeder_tag, feeder_prerelease=opt.feeder_prerelease,
                                     reshade_proxy=opt.reshade_proxy, opti_proxy=opt.opti_proxy,
                                     opti_build=opt.opti_build, dxvk=opt.dxvk, fps_cap=opt.fps_cap,
                                     highlight_protect=opt.highlight_protect,
                                     hud_untouched=opt.hud_untouched))
    # the tail (dlssnr .. dxvk) is core/'s own: everything after the dials
    tail = [x for x in rest[1:] if not x.startswith("provider ")]
    return out + tail


@contextlib.contextmanager
def _twin():
    old = (profiles.list_profiles, profiles.load, profiles._from_dict, profiles.describe)
    profiles.list_profiles, profiles.load, profiles._from_dict = _fixed_list, _fixed_load, _fixed_from
    real_describe = old[3]

    def desc(opt):
        profiles.describe = real_describe
        try:
            return _fixed_describe(opt)
        finally:
            profiles.describe = desc
    profiles.describe = desc
    try:
        yield
    finally:
        profiles.list_profiles, profiles.load, profiles._from_dict, profiles.describe = old


def py_fixed(req):
    with _twin():
        ans = py_answer(req)
    ops = {req.get("op")} | {s.get("op") for s in req.get("steps", ())}
    fid = "profiles-dials" if ops & {"describe", "from_dict"} else "profiles-list"
    if "load" in ops and "list" not in ops:
        fid = "profiles-dials" if '"provider"' in json.dumps(req) else "profiles-list"
    return {"id": fid, "ans": ans}


def FIXED(base):
    """Proofs: core/'s answer ("a") is the bug, the port's the fix; the
    folder listing beside it is the same on both sides."""
    B = list(profiles.BUILTINS)
    out = []

    def proof(fid, i, op, bug, fixed, files=(), **kw):
        req = {"op": op, "dir": str(base / f"fix{i}"), "pdir": "{side}\\profiles",
               "files": list(files), "attrs": [], **kw}
        py = py_answer(req)
        assert py["a"] == bug, (fid, py["a"])
        out.append({"id": fid, "req": req, "py": py, "rs": dict(py, a=fixed)})
    bad = [["profiles/mine.json", json.dumps({"name": "Mine"}).encode().hex()],
           ["profiles/latin1.json", b'{"name": "caf\xe9"}'.hex()]]
    deep = [["profiles/mine.json", json.dumps({"name": "Mine"}).encode().hex()],
            ["profiles/deep.json", (b"[" * 5000 + b"]" * 5000).hex()]]
    # one non-UTF-8 or too-deep file took every profile, built-ins included, away
    proof("profiles-list", 1, "list", {"err": "UnicodeDecodeError"}, {"ok": B + ["latin1", "Mine"]}, bad)
    proof("profiles-list", 2, "list", {"err": "RecursionError"}, {"ok": B + ["deep", "Mine"]}, deep)
    proof("profiles-list", 3, "load", {"err": "UnicodeDecodeError"},
          {"err": "ValueError", "msg": "Profile 'latin1' is not valid JSON: 'utf-8' codec can't decode "
           "byte 0xe9 in position 13: invalid continuation byte"}, bad, name=_n("latin1"))
    # a hand-edited dial raised out of the summary / the load
    proof("profiles-dials", 4, "describe", {"err": "ValueError", "msg": "invalid literal for int() with base 10: 'x'"},
          {"ok": ["route native"]}, opt='{"path": "native", "feed": {"work_resolution": "x"}}')
    # (a provider that is no whole number - proof 5 until 3.0 - now keeps
    # the default in core/ too: profiles._from_dict, gate 3.0)
    return out
