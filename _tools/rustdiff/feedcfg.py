r"""core/feedcfg.py against the port: number() on every shape a locale or a
person can write, read() and the exact bytes write()/write_bridge() leave
on disk - over existing files with foreign keys, comments, CRLF, a BOM,
UTF-16, garbage bytes, duplicates, a huge file, a read-only or hidden file,
a folder in the file's place and a missing folder - and describe().

A write question names a scratch folder and what to put in it first; both
sides build that same folder, write, and answer with the bytes written.
"""
from __future__ import annotations

import ctypes
import itertools
import math
import os
import shutil
import stat
from pathlib import Path

from core import feedcfg


def _attrs(p: Path, a: int) -> None:
    ctypes.windll.kernel32.SetFileAttributesW(str(p), a)


def _wipe(d: Path) -> None:
    if d.exists():
        for p in d.iterdir():
            try:
                os.chmod(p, stat.S_IWRITE)
            except OSError:
                pass
            _attrs(p, 0x80)
        shutil.rmtree(d, ignore_errors=True)


def _setup(req: dict, name: str) -> Path:
    d = Path(req["dir"])
    _wipe(d)
    kind = req.get("kind", "none")
    if kind == "nodir":
        d.parent.mkdir(parents=True, exist_ok=True)
        return d
    d.mkdir(parents=True, exist_ok=True)
    f = d / name
    if kind in ("file", "readonly", "hidden"):
        f.write_bytes(bytes.fromhex(req.get("pre", "")))
        if kind == "readonly":
            _attrs(f, 0x1)
        elif kind == "hidden":
            _attrs(f, 0x2)
    elif kind == "dir":
        f.mkdir()
    return d


def _float(x: float):
    return x if math.isfinite(x) else repr(x)


def _written(p: Path):
    try:
        b = p.read_bytes().hex()
    except OSError:
        b = None
    return {"ok": {"path": str(p), "bytes": b}}


def py_answer(req: dict):
    op = req["op"]
    try:
        if op == "number":
            return {"ok": _float(feedcfg.number(req.get("v"), req.get("fallback", 0.0)))}
        if op == "read":
            d = _setup(req, feedcfg.NAME)
            return {"ok": list(map(list, feedcfg.read(d / feedcfg.NAME).items()))}
        if op == "write":
            d = _setup(req, feedcfg.NAME)
            return _written(feedcfg.write(d, req.get("settings"), req.get("host_window")))
        if op == "write_bridge":
            d = _setup(req, feedcfg.BRIDGE_NAME)
            return _written(feedcfg.write_bridge(d, req.get("settings")))
        if op == "describe":
            return {"ok": feedcfg.describe(req.get("settings"))}
        if op == "describe_bridge":
            return {"ok": feedcfg.describe_bridge(req.get("settings"))}
        if op == "bridge_defaults":
            return {"ok": feedcfg.bridge_defaults(req.get("native"))}
        if op == "tables":
            return {"ok": {
                "defaults": list(map(list, feedcfg.defaults().items())),
                "presets": list(map(list, feedcfg.PRESETS.items())),
                "hdr": list(map(list, feedcfg.HDR.items())),
                "depth": list(map(list, feedcfg.DEPTH.items())),
                "mode": list(map(list, feedcfg.MODE.items())),
                "ofa_grid": list(map(list, feedcfg.OFA_GRID.items())),
                "ofa_perf": list(map(list, feedcfg.OFA_PERF.items())),
                "carry": list(map(list, feedcfg.BRIDGE_CARRY.items())),
                "names": [feedcfg.NAME, feedcfg.BRIDGE_NAME, feedcfg.BRIDGE_STAMP]}}
    except Exception as e:      # an uncaught exception is an answer too
        return {"err": type(e).__name__}
    return {"err": f"unknown op {op}"}


NUMBERS = [None, True, False, 0, 1, -1, 2.5, 1e300, -0.0, 18446744073709551615, "", " ", "1",
           " 2 ", "1,000", "1,5", "1,000,5", "1.000", "+.5", "-.5", "5.", ".", "1.e5", "1e5",
           "1E+5", "1e-5", "1e", "e5", "1e400", "-1e400", "1e1_0", "1_000", "1_000.5", "_1",
           "1_", "1__0", "1_.5", "0x10", "inf", "-inf", "+inf", "Infinity", "-INFINITY", "nan",
           "-nan", "NaN", "in f", "infinit", "\u0661.\u0665", "\u0661\u066b\u0665",
           "\uff11\uff12", "\U0001d7d9", "\u00b2", "\u2167", "\x1c5\x85", "\u20035\u3000",
           "1 2", "1,", ",5", ",", "abc", "1.5.5", "--1", "+-1", "1e+-5", "\u00e9", "\x00",
           "1\x00", [], [1], {}, {"a": 1}, "9" * 400, "0." + "0" * 400 + "1",
           "1" + "0" * 310, "2.675", "0.0005", "1234.5625"]

CFG_REAL = (b"enabled=1\nmode=2\nhdr=-1\ndepth_inverted=-1\nflags=-1\nreset_every=0\n"
            b"warmup_rebuild=180\nrebuild=0\nlog_frames=3\ncreate_delay=60\npreset=0\n"
            b"work_resolution=100\nmv_scale_x=1.000\nmv_scale_y=1.000\n")

PRE = {
    "real": CFG_REAL,
    "crlf": CFG_REAL.replace(b"\n", b"\r\n"),
    "cr": CFG_REAL.replace(b"\n", b"\r"),
    "bom": b"\xef\xbb\xbf" + CFG_REAL,
    "utf16": CFG_REAL.decode().encode("utf-16"),
    "utf16le": CFG_REAL.decode().encode("utf-16-le"),
    "locale69": b"enabled=1\r\nmv_scale_x=1,000\r\nmv_scale_y=0,500000\r\npreset=5\r\n",
    "foreign": (b"# my notes\n; old style\nenabled = 0 \nmy_key=hello world\n  spaced key  =  v \n"
                b"=novalue\nnovalue=\nno equals here\nurl=http://x?a=b=c\n\n\n"
                b"mv_scale_extra=2,25\nmv_scale_bad=oops\nhost_window=1\n"),
    "dups": b"preset=5\npreset=6\nzzz=1\nzzz=2\nPRESET=7\n",
    "garbage": bytes(range(256)) + b"\nenabled=\xff\xfe1\nkey\xc3=\xe2\x82\n\xed\xa0\x80=1\n",
    "linebreaks": "a=1\x0bb=2\x0cc=3\x1cd=4\x85e=5\u2028f=6\u2029g=7\n".encode(),
    "unicode": "\u00f6zel=\u00e7\u0131kt\u0131\npreset=\u0665\n\U0001f600=1\n".encode(),
    "nul": b"enabled=1\x00\nmode\x00=2\n",
    "empty": b"",
    "spaces": b"   \n\t\n",
    "truncated": CFG_REAL[:37],
    "huge": b"".join(b"k%d=%d\n" % (i, i) for i in range(6000)) + b"mv_scale_x=3\n",
    "longline": b"x=" + b"y" * 200000 + b"\n",
    "values": b"enabled=True\nmode=[1]\nwork_resolution=50.0\nmv_scale_x=inf\nmv_scale_y=nan\n",
}

BRIDGE_PRE = {
    "ours": b"# dlss5-bridge keep\n# written by dlss5-autopilot\nvk_mirror=1\nsynth=1\n",
    "theirs": (b"# dlss5-bridge 1.4.12\nofa_grid=2\nofa_perf=10\nmv_sign_x=0\nmv_sign_y=1\n"
               b"source=AUTO\nsynth=0\nsynth_after=0\nunwrap=2\nvk_sync=0\nvk_present=0\n"
               b"vk_mirror=1\nlog=1\n"),
    "theirs_crlf": (b"# dlss5-bridge 1.5.0\r\nofa_grid=4\r\nsource= dxgi \r\nsynth=1,0\r\n"
                    b"unwrap=1.000\r\nvk_sync=x\r\nfoo=bar\r\n"),
    "theirs_cr": b"# dlss5-bridge 1.5.0\rofa_grid=1\rsource=auto\r",
    "bom": b"\xef\xbb\xbf# dlss5-bridge 1.4.12\nofa_grid=4\nlog=1\n",
    "nostamp": b"ofa_grid=4\nsynth=1\n",
    "stamp_only": b"# dlss5-bridge ",
    "stamp_space": b"  # dlss5-bridge 1.0  \nofa_perf=5\n",
    "keep_spaced": b"# dlss5-bridge keep   \nofa_grid=2\n",
    "stamp_vt": b"# dlss5-bridge 1.0\x0bofa_grid=4\nofa_perf=5\n",
    "garbage": b"\xff\xfe# dlss5-bridge 1.0\n\x00ofa_grid=4\n",
    "utf16": "# dlss5-bridge 1.0\nofa_grid=4\n".encode("utf-16"),
    "empty": b"",
}

SETTINGS = [None, {}, {"work_resolution": 75}, {"work_resolution": "75"},
            {"mv_scale_x": "1,5"}, {"mv_scale_x": True}, {"mv_scale_y": None},
            {"mv_scale_x": "garbage"}, {"mv_scale_x": 1e300}, {"mv_scale_x": "inf"},
            {"mv_scale_x": "nan"}, {"mv_scale_x": "-1e400"}, {"mv_scale_x": "\u0661.\u0665"},
            {"mv_scale_x": [1]}, {"preset": 5.0}, {"preset": 13}, {"x": 1.5}, {"x": 2.675},
            {"x": [1, "a", None, 2.5]}, {"x": {"a": None, "b": "it's"}}, {"x": "line\nbreak"},
            {"x": "cr\rhere"}, {"\u00f6": "\u00e9"}, {"mv_scale_q": "3"}, {"mv_scale_q": "bad"},
            {"enabled": 1e300}, {"enabled": 1e-300}, {"enabled": -0.0}, {"enabled": False},
            {"enabled": True}, {"host_window": 0}, {"synth": 1, "synth_after": 3},
            {"ofa_grid": 4, "source": "dxgi"},
            [["a", 1], ["mv_scale_x", "2"]], ["ab"], ["ab", "mv"], "abc", 5, 0, "", [], True,
            [[1, 2.5]], [[1, 2]], [[[1], 2]], [["a", 1, 2]], [5], [None], [{"a": 1, "b": 2}],
            [[None, 2.5]], [[True, 2.5], [1, 3.5]], [[1.0, 0.5]], [[{"a": 1}, 1]],
            {"k" + str(i): i for i in range(50)}]

HOSTS = ["absent", None, True, False, 0, 1, "", "x", [], [0]]

DESCRIBE = [None, [], "x", 5, {}, {"work_resolution": 75}, {"work_resolution": "75,5"},
            {"work_resolution": "inf"}, {"work_resolution": "nan"}, {"work_resolution": 1e300},
            {"work_resolution": "bad"}, {"work_resolution": None}, {"work_resolution": 100.9},
            {"work_resolution": 99.99}, {"preset": 5}, {"preset": "6"}, {"preset": 99},
            {"preset": -0.5}, {"preset": 13.7}, {"preset": "1e400"}, {"preset": True},
            {"hdr": 0}, {"hdr": 1}, {"hdr": 7}, {"hdr": "-1"}, {"hdr": "-1.9"}, {"hdr": "x"},
            {"depth_inverted": 1}, {"depth_inverted": 2}, {"depth_inverted": "nan"},
            {"mv_scale_x": 1.0000001}, {"mv_scale_x": 1.00001}, {"mv_scale_y": "0,5"},
            {"mv_scale_y": "inf"}, {"mv_scale_y": "nan"}, {"mv_scale_x": -1},
            {"work_resolution": 50, "preset": 12, "hdr": 1, "depth_inverted": 0,
             "mv_scale_x": 2, "mv_scale_y": 0.5}]

DESCRIBE_BRIDGE = [None, [], "x", {}, {"synth": 1}, {"synth": 1, "synth_after": 3},
                   {"synth": "1", "synth_after": [1]}, {"synth": "1,0"}, {"synth": "inf"},
                   {"synth": "nan"}, {"synth": 0.5}, {"synth": -1, "synth_after": None},
                   {"ofa_grid": 2}, {"ofa_grid": 4}, {"ofa_grid": "1"}, {"ofa_grid": 0},
                   {"ofa_grid": 7}, {"ofa_grid": None}, {"ofa_grid": "x"}, {"ofa_grid": "inf"},
                   {"ofa_grid": 4.5}, {"ofa_grid": [4]}, {"ofa_perf": 20}, {"ofa_perf": 10},
                   {"ofa_perf": "5"}, {"ofa_perf": 3}, {"ofa_perf": "nan"}, {"ofa_perf": 1e300},
                   {"synth": 1, "synth_after": 3, "ofa_grid": 1, "ofa_perf": 5}]


def requests(base: Path, games: list[Path]):
    yield {"op": "tables"}
    for v in NUMBERS:
        for fb in (0.0, 1.0, -1.0, 2.5):
            yield {"op": "number", "v": v, "fallback": fb}
    n = itertools.count()

    def dirq(op, kind, pre=b"", **kw):
        return dict(op=op, dir=str(base / "w" / f"{next(n):05d}"), kind=kind,
                    pre=pre.hex(), **kw)

    for kind in ("none", "dir", "nodir"):
        yield dirq("read", kind)
    for name, pre in PRE.items():
        yield dirq("read", "file", pre)
        yield dirq("read", "readonly", pre)
    # every existing file, every settings shape
    for name, pre in PRE.items():
        for s in SETTINGS[:8] + SETTINGS[-1:]:
            yield dirq("write", "file", pre, settings=s)
    for s, h in itertools.product(SETTINGS, HOSTS):
        kw = {"settings": s}
        if h != "absent":
            kw["host_window"] = h
        yield dirq("write", "none", **kw)
    for kind in ("readonly", "hidden", "dir", "nodir"):
        for s in (None, {"work_resolution": 75}, "abc"):
            yield dirq("write", kind, CFG_REAL, settings=s, host_window=True)
    yield dirq("write", "file", PRE["foreign"], settings={"x": 1}, host_window=False)
    # the bridge's file
    for name, pre in BRIDGE_PRE.items():
        for s in (None, {"vk_mirror": 1, "synth": 0, "synth_after": 0},
                  {"vk_mirror": 1, "synth": 1, "synth_after": 3}, {"x": [1, None]},
                  [["a", 1]], "abc", 5):
            yield dirq("write_bridge", "file", pre, settings=s)
    for name, pre in PRE.items():
        yield dirq("write_bridge", "file", pre, settings={"synth": 1})
    for kind in ("none", "readonly", "hidden", "dir", "nodir"):
        yield dirq("write_bridge", kind, BRIDGE_PRE["theirs"], settings={"synth": 1})
    for s in SETTINGS:
        yield dirq("write_bridge", "none", settings=s)
    for s in DESCRIBE:
        yield {"op": "describe", "settings": s}
    for s in DESCRIBE_BRIDGE:
        yield {"op": "describe_bridge", "settings": s}
    for v in (True, False, None, 0, 1, "", "x", [], [0]):
        yield {"op": "bridge_defaults", "native": v}
    # runs once the last question is answered: read-only and hidden files
    # would keep the harness from removing the scratch folder
    for d in (base / "w").glob("*"):
        _wipe(d)


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
import contextlib  # noqa: E402
import pathlib  # noqa: E402

_BREAKS = "\n\r\x0b\x0c\x1c\x1d\x1e\x85\u2028\u2029"


def _one_line(s):
    return "".join(" " if c in _BREAKS else c for c in s)


def _decode(b: bytes) -> str:
    if b[:2] in (b"\xff\xfe", b"\xfe\xff"):
        return b.decode("utf-16", "replace")
    return b.decode("utf-8-sig", "replace")


@contextlib.contextmanager
def _twin(req):
    """core/feedcfg with the port's four fixes: a non-finite number in
    describe is the fallback (feedcfg-inf), a BOM/UTF-16 cfg decoded
    (feedcfg-bom), a hidden/system cfg written with the bits lifted
    (feedcfg-hidden), line breaks in written keys/values as spaces
    (feedcfg-newline, on the settings passed in: read() cannot return one)."""
    old_num, old_rt, old_wt = feedcfg.number, pathlib.Path.read_text, pathlib.Path.write_text

    def num(v, fallback=0.0):
        x = old_num(v, fallback)
        return x if math.isfinite(x) else float(fallback)

    def rt(self, encoding=None, errors=None, newline=None):
        if self.name in (feedcfg.NAME, feedcfg.BRIDGE_NAME):
            t = _decode(self.read_bytes())
            return t.replace("\r\n", "\n").replace("\r", "\n")
        return old_rt(self, encoding=encoding, errors=errors, newline=newline)

    def wt(self, data, encoding=None, errors=None, newline=None):
        a = ctypes.windll.kernel32.GetFileAttributesW(str(self))
        lift = a != 0xFFFFFFFF and not a & 0x10 and a & 0x6
        if lift:
            ctypes.windll.kernel32.SetFileAttributesW(str(self), a & ~0x6)
        try:
            return old_wt(self, data, encoding=encoding, errors=errors, newline=newline)
        finally:
            if lift:
                ctypes.windll.kernel32.SetFileAttributesW(str(self), a)
    if req["op"] in ("describe", "describe_bridge"):
        feedcfg.number = num
    pathlib.Path.read_text, pathlib.Path.write_text = rt, wt
    try:
        yield
    finally:
        feedcfg.number = old_num
        pathlib.Path.read_text, pathlib.Path.write_text = old_rt, old_wt


def _clean(s):
    if isinstance(s, dict):
        return {(_one_line(k) if isinstance(k, str) else k): (_one_line(v) if isinstance(v, str) else v)
                for k, v in s.items()}
    return s


def py_fixed(req):
    op = req.get("op")
    if op not in ("describe", "describe_bridge", "read", "write", "write_bridge"):
        return None
    r = dict(req)
    if "settings" in r and op in ("write", "write_bridge"):
        r["settings"] = _clean(r["settings"])
    with _twin(req):
        ans = py_answer(r)
    pre = bytes.fromhex(req.get("pre") or "")
    if op.startswith("describe"):
        fid = "feedcfg-inf"
    elif req.get("kind") == "hidden":
        fid = "feedcfg-hidden"
    elif pre[:3] == b"\xef\xbb\xbf" or pre[:2] in (b"\xff\xfe", b"\xfe\xff"):
        fid = "feedcfg-bom"
    else:
        fid = "feedcfg-newline"
    return {"id": fid, "ans": ans}


def FIXED(base):
    d = base / "fix"
    n = itertools.count()

    def q(op, kind, pre=b"", **kw):
        return dict(op=op, dir=str(d / f"{next(n):03d}"), kind=kind, pre=pre.hex(), **kw)
    out = []
    for s, err in (({"work_resolution": "inf", "mv_scale_x": "nan"}, "OverflowError"),
                   ({"preset": "nan"}, "ValueError"), ({"hdr": "-1e400", "depth_inverted": "inf"}, "OverflowError")):
        out.append({"id": "feedcfg-inf", "req": {"op": "describe", "settings": s},
                    "py": {"err": err}, "rs": {"ok": []}})
    out.append({"id": "feedcfg-inf", "req": {"op": "describe_bridge", "settings": {"synth": "1e400"}},
                "py": {"err": "OverflowError"}, "rs": {"ok": []}})
    out.append({"id": "feedcfg-bom", "req": q("read", "file", b"\xef\xbb\xbfpreset=5\nhdr=1\n"),
                "py": {"ok": [["\ufeffpreset", "5"], ["hdr", "1"]]},
                "rs": {"ok": [["preset", "5"], ["hdr", "1"]]}})
    out.append({"id": "feedcfg-bom", "req": q("read", "file", "preset=5\n".encode("utf-16")),
                "py": py_answer(q("read", "file", "preset=5\n".encode("utf-16"))),
                "rs": {"ok": [["preset", "5"]]}})
    # the port's hidden write = core/'s write of the same file not hidden
    hid = q("write", "hidden", CFG_REAL, settings={"work_resolution": 75})
    vis = py_answer(dict(hid, kind="file", dir=str(d / "vis")))
    vis["ok"]["path"] = str(Path(hid["dir"]) / feedcfg.NAME)
    out.append({"id": "feedcfg-hidden", "req": hid, "py": {"err": "PermissionError"}, "rs": vis})
    nl = q("write", "none", settings={"x": "a\nb=1"})
    sp = py_answer(dict(nl, settings={"x": "a b=1"}, dir=str(d / "sp")))
    sp["ok"]["path"] = str(Path(nl["dir"]) / feedcfg.NAME)
    out.append({"id": "feedcfg-newline", "req": nl, "py": py_answer(dict(nl, dir=str(d / "nl0"))) and
                _repath(py_answer(dict(nl, dir=str(d / "nl0"))), nl), "rs": sp})
    return out


def _repath(a, req):
    if "ok" in a and isinstance(a["ok"], dict):
        a["ok"]["path"] = str(Path(req["dir"]) / feedcfg.NAME)
    return a
