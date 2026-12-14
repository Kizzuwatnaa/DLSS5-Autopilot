r"""core/remix.py against the port: finding the .trex runtime, which DLSS 5
fork it is, where rtx.conf lives, and the bytes set_option/remove_option
write into it.

Every write question gets two identical copies of its file, one under
__py__ and one under __rs__, so each side edits its own and the answer
carries the bytes left on disk. The real GTA IV rtx.conf on this machine
is read in place and edited only as a copy.
"""
from __future__ import annotations

import os
import shutil
import stat
import subprocess
from pathlib import Path

from core import remix

from . import touch

MB = 1 << 20
UP = b"rtx.neuralUplift"
NR = b"rtx.neuralRendering"

CONFS = {
    "empty": b"",
    "crlf_has": b"a = 1\r\nrtx.neuralUplift.enable = False\r\nb = 2\r\n",
    "crlf_nofinal": b"a = 1\r\nrtx.skyIndirectRadianceScale = 3",
    "lf_nofinal": b"a = 1\nb = 2",
    "lf_final": b"a = 1\nb = 2\n",
    "cr_only": b"a = 1\rrtx.neuralUplift.enable = 0\rb = 2",
    "mixed": b"a\nb\r\nc",
    "dups": (b"rtx.neuralUplift.enable = 1\r\nx = 1\r\nrtx.neuralUplift.enable=2\r\n"
             b"  \trtx.neuralUplift.enable \t= 3"),
    "spaces": b"   rtx.neuralRendering.enable=True\n\trtx.neuralRendering.enable\t\t= x\n",
    "comment": b"# rtx.neuralUplift.enable = True\n;rtx.neuralUplift.enable = True\n",
    "prefix": b"rtx.neuralUplift.enableX = 1\nrtx.neuralUplift.enable.x = 2\nrtx.neuralUplift.enable\n",
    "bom": b"\xef\xbb\xbfrtx.neuralUplift.enable = False\r\nb = 2\r\n",
    "bom_only": b"\xef\xbb\xbf",
    "utf16": "rtx.neuralUplift.enable = False\r\n".encode("utf-16"),
    "nulbytes": b"\x00\x01rtx.neuralUplift.enable = 1\x00\n\xff\xfe",
    "blank_lines": b"\n\n\r\n\r\r",
    "only_key": b"rtx.neuralUplift.enable = True",
    "only_key_nl": b"rtx.neuralUplift.enable = True\r\n",
    "trailing_blank": b"rtx.neuralUplift.enable = True\r\n\r\n",
    "eq_first": b"=x\n = y\n",
    "huge": b"x = " + b"y" * (2 * MB) + b"\r\nrtx.neuralRendering.enable = 0\r\n" * 3,
    "latin": "caf\u00e9 = 1\nrtx.\u00f6 = 2\n".encode("latin-1"),
    "utf8": "rtx.\u00f6 = 2\n".encode("utf-8"),
}
KEYS = ["rtx.neuralUplift.enable", "rtx.neuralRendering.enable", " rtx.neuralUplift.enable",
        "", "a", "rtx.\u00f6", 5, None, ["x"]]
VALUES = [("True",), ("False",), (), (True,), (0,), (None,), ("\u00f6",), ("1 # c",)]
HADS = [(True,), (False,), (), (0,), ("x",), (None,)]


def _twin(p: str) -> str:
    return p.replace(os.sep + "__rs__" + os.sep, os.sep + "__py__" + os.sep, 1)


def _after(p: Path):
    try:
        return p.read_bytes().decode("latin-1")
    except OSError:
        return None


def py_answer(req: dict):
    op = req["op"]
    try:
        if op in ("set_option", "remove_option"):
            raw = req["path"]
            p = Path(_twin(raw)) if isinstance(raw, str) else raw
            if op == "set_option":
                extra = (req["value"],) if "value" in req else ()
                r = remix.set_option(p, req["key"], *extra)
            else:
                extra = (req["had"],) if "had" in req else ()
                r = remix.remove_option(p, req["key"], *extra)
            return {"ok": [r, _after(Path(p))]}
        if op == "find_runtime":
            t = remix.find_runtime(req["path"] if not isinstance(req["path"], str) else Path(req["path"]))
            return {"ok": None if t is None else str(t)}
        if op == "is_remix_game":
            return {"ok": remix.is_remix_game(req["path"])}
        if op == "runtime_flavour":
            return {"ok": remix.runtime_flavour(req["path"])}
        if op == "enable_key":
            return {"ok": remix.enable_key(req["flavour"])}
        if op == "conf_path":
            return {"ok": str(remix.conf_path(req["game"], req["trex"]))}
        if op == "log_path":
            return {"ok": str(remix.log_path(req["path"]))}
        if op == "ends_with_newline":
            return {"ok": remix.ends_with_newline(req["path"])}
        if op == "option_set":
            return {"ok": remix.option_set(req["path"], req["key"])}
        if op == "consts":
            return {"ok": {
                "TREX": remix.TREX, "RUNTIME_DLL": remix.RUNTIME_DLL,
                "REMIX_NVNGX": remix.REMIX_NVNGX, "DLSSNR": remix.DLSSNR,
                "CONF": remix.CONF, "LOG": str(remix.LOG),
                "UPLIFT": remix.UPLIFT, "NEURAL": remix.NEURAL,
                "PREFIX": [list(kv) for kv in remix.PREFIX.items()],
                "LOADED": remix.LOADED, "INITIALISED": remix.INITIALISED,
                "NR_LOADED": remix.NR_LOADED, "NR_INACTIVE": remix.NR_INACTIVE,
                "FAILURES": [list(kv) for kv in remix.FAILURES],
            }}
        if op == "findall":
            rx = {"created": remix.CREATED_RE, "evaluated": remix.NR_EVALUATED_RE}.get(
                req["re"], remix.NR_SKIPPED_RE)
            return {"ok": [list(m) if isinstance(m, tuple) else m
                           for m in rx.findall(req["text"])]}
    except Exception as e:  # noqa: BLE001 - the class is the answer
        return {"err": type(e).__name__}
    return {"err": f"unknown op {op}"}


def _dll(trex: Path, data: bytes) -> Path:
    return touch(trex / "d3d9.dll", data)


def _layouts(base: Path) -> list[Path]:
    """Folders for find_runtime: every layout it knows and the near misses."""
    out = []

    def g(name: str) -> Path:
        d = base / "layouts" / name
        d.mkdir(parents=True, exist_ok=True)
        out.append(d)
        return d

    _dll(g("GtaLike") / ".trex", UP)
    touch(out[-1] / "GTAIV.exe", b"MZ")
    touch(out[-1] / "d3d9.dll", b"bridge")
    _dll(g("PortalLike") / "bin" / ".trex", NR)
    _dll(g("Deep2") / "a" / "b" / ".trex", b"")
    _dll(g("Deep3") / "a" / "b" / "c" / ".trex", b"")
    (g("EmptyTrex") / ".trex").mkdir(exist_ok=True)
    (g("DllIsDir") / ".trex" / "d3d9.dll").mkdir(parents=True, exist_ok=True)
    touch(g("PlainD3D9") / "d3d9.dll", b"MZ")
    touch(g("TrexIsFile") / ".trex", b"x")
    _dll(g("Skipped") / "content" / ".trex", b"")
    _dll(out[-1] / "Data" / ".trex", b"")
    _dll(out[-1] / "PC" / ".trex", b"")
    _dll(out[-1] / "steamapps" / "x" / ".trex", b"")
    _dll(g("DotFolder") / ".hidden" / ".trex", b"")
    _dll(g("TwoCands") / "zzz" / ".trex", b"")
    _dll(out[-1] / "Bin" / ".trex", b"")
    _dll(out[-1] / "a" / "x" / ".trex", b"")
    touch(g("UpperCase") / "sub" / ".TREX" / "D3D9.DLL", b"")
    _dll(g("Unicode\u00f6\u4e2d") / "\u00e9t\u00e9" / ".trex", UP + NR)
    d = g("Wide")
    for i in range(300):
        (d / f"d{i:03}").mkdir(exist_ok=True)
    _dll(d / "d299" / "deeper" / ".trex", b"")
    _dll(d / "d150" / "skipme" / "x" / ".trex", b"")
    # a junction is a directory to scandir, a symlink is not
    target = base / "layouts_target"
    _dll(target / ".trex", b"")
    d = g("Junction")
    subprocess.run(["cmd", "/c", "mklink", "/J", str(d / "jn"), str(target)],
                   capture_output=True)
    d = g("Symlink")
    try:
        os.symlink(target, d / "ln", target_is_directory=True)
    except OSError:
        pass
    touch(base / "layouts" / "afile.txt", b"x")
    return out


def _flavours(base: Path) -> list[Path]:
    out = []
    cases = {
        "uplift": UP + b"\0" + UP + b".bypassCallerCheck",
        "neural": b"xx" + NR,
        "both": UP + NR,
        "none": b"rtx.neural",
        "partial": b"rtx.neuralUplif rtx.neuralRenderin",
        "empty": b"",
        "end": b"\0" * 100 + NR,
        "straddle_up": b"\0" * ((1 << 22) - 7) + UP + b"\0" * 10,
        "straddle_nr": b"\0" * ((1 << 22) - 1) + NR,
        "second_chunk": b"\0" * ((1 << 22) + 5) + UP,
        "far": b"\0" * (9 * MB) + NR + b"\0" * 7 + UP,
        "split_both": UP + b"\0" * (5 * MB) + NR,
        "case": b"RTX.NEURALUPLIFT",
    }
    for name, data in cases.items():
        t = base / "flav" / name / ".trex"
        _dll(t, data)
        out.append(t)
    (base / "flav" / "dir" / ".trex" / "d3d9.dll").mkdir(parents=True, exist_ok=True)
    out.append(base / "flav" / "dir" / ".trex")
    out.append(base / "flav" / "missing" / ".trex")
    return out


def _conf_cases(base: Path):
    """(game, trex) pairs for conf_path."""
    c = base / "confs"
    a = c / "beside"
    touch(a / "rtx.conf", b"x")
    (a / ".trex").mkdir(parents=True, exist_ok=True)
    yield a, a / ".trex"
    b = c / "gameonly"
    touch(b / "rtx.conf", b"x")
    (b / "bin" / ".trex").mkdir(parents=True, exist_ok=True)
    yield b, b / "bin" / ".trex"
    d = c / "both"
    touch(d / "rtx.conf", b"x")
    touch(d / "bin" / "rtx.conf", b"x")
    yield d, d / "bin" / ".trex"
    e = c / "neither"
    (e / "bin").mkdir(parents=True, exist_ok=True)
    yield e, e / "bin" / ".trex"
    f = c / "confdir"
    (f / "rtx.conf").mkdir(parents=True, exist_ok=True)
    (f / "bin" / "rtx.conf").mkdir(parents=True, exist_ok=True)
    yield f, f / "bin" / ".trex"
    g = c / "upper"
    touch(g / "RTX.CONF", b"x")
    yield g, g / "x" / ".trex"


def _write_files(base: Path, name: str, data: bytes | None, kind: str = "file"):
    """Two copies of one conf, py and rs; returns the rs path."""
    paths = []
    # __fx__: the third copy, edited by the twin of the port's fixes
    for side in ("__py__", "__rs__", "__fx__"):
        d = base / "w" / side / name
        if kind == "dir":
            p = d / "rtx.conf"
            p.mkdir(parents=True, exist_ok=True)
        elif kind == "parentfile":
            touch(d / "blocker", b"x")
            p = d / "blocker" / "rtx.conf"
        elif kind == "newdir":
            d.mkdir(parents=True, exist_ok=True)
            p = d / "new" / "deeper" / "rtx.conf"
        elif data is None:
            d.mkdir(parents=True, exist_ok=True)
            p = d / "rtx.conf"
        else:
            p = touch(d / "rtx.conf", data)
        paths.append(p)
    return paths[:2]


def _gta_conf(games: list[Path]) -> bytes | None:
    for gdir in games:
        t = remix.find_runtime(gdir)
        if t is not None:
            p = remix.conf_path(gdir, t)
            if p.is_file():
                return p.read_bytes()
    return None


def _write_requests(base: Path, games: list[Path]):
    confs = dict(CONFS)
    real = _gta_conf(games)
    if real is not None:
        confs["real_gta4"] = real
    special = {"missing": (None, "file"), "isdir": (None, "dir"),
               "parentfile": (None, "parentfile"), "newdir": (None, "newdir")}
    n = 0
    for cname, (data, kind) in [(k, (v, "file")) for k, v in confs.items()] + list(special.items()):
        for key in KEYS:
            for value in VALUES:
                if cname == "huge" and (value not in (("True",),) or not isinstance(key, str)):
                    continue
                n += 1
                py, rs = _write_files(base, f"s{n}_{cname}", data, kind)
                req = {"op": "set_option", "path": str(rs), "key": key, "n": n}
                if value:
                    req["value"] = value[0]
                yield req
            for had in HADS:
                if cname == "huge" and had != ():
                    continue
                n += 1
                py, rs = _write_files(base, f"r{n}_{cname}", data, kind)
                req = {"op": "remove_option", "path": str(rs), "key": key, "n": n}
                if had:
                    req["had"] = had[0]
                yield req
    # set then remove gives the file back byte for byte (the install/uninstall pair)
    for cname, data in confs.items():
        for key in KEYS[:2]:
            n += 1
            py, rs = _write_files(base, f"rt{n}_{cname}", data)
            had = remix.ends_with_newline(rs)
            yield {"op": "set_option", "path": str(rs), "key": key}
            yield {"op": "remove_option", "path": str(rs), "key": key, "had": had}
    # read-only file: the write fails, False, file unchanged
    for key in KEYS[:2]:
        n += 1
        py, rs = _write_files(base, f"ro{n}", CONFS["crlf_has"])
        for p in (py, rs, _fx(str(rs))):
            os.chmod(p, stat.S_IREAD)
        yield {"op": "set_option", "path": str(rs), "key": key}
        yield {"op": "remove_option", "path": str(rs), "key": key}
        yield {"op": "option_set", "path": str(rs), "key": key}
        yield {"op": "ends_with_newline", "path": str(rs)}
        for p in (py, rs, _fx(str(rs))):
            os.chmod(p, stat.S_IREAD | stat.S_IWRITE)
    # wrong types for the path
    for bad in (5, None, ["x"]):
        yield {"op": "set_option", "path": bad, "key": KEYS[0]}
        yield {"op": "remove_option", "path": bad, "key": KEYS[0]}


def _read_requests(base: Path):
    for cname, data in CONFS.items():
        p = touch(base / "rd" / cname / "rtx.conf", data)
        yield {"op": "ends_with_newline", "path": str(p)}
        for key in KEYS:
            yield {"op": "option_set", "path": str(p), "key": key}
    for p in (base / "rd" / "missing.conf", base / "rd"):
        yield {"op": "ends_with_newline", "path": str(p)}
        for key in KEYS:
            yield {"op": "option_set", "path": str(p), "key": key}
    for bad in (5, None):
        yield {"op": "ends_with_newline", "path": bad}
        yield {"op": "option_set", "path": bad, "key": KEYS[0]}


TEXTS = [
    "[DLSS-NR] Created the Neural Uplift feature (id 18, preset 0) at 1920x1080\n",
    "[DLSS-NR] Created the Neural Uplift feature (id 18, preset 0)\n"
    "[DLSS-NR] Created the X_y 2 feature (id 1, preset 22) at 3840x2160\r\n",
    "[DLSS-NR] Created the \u00f6\u00e7 feature (id \u0661\u0662, preset \u0663) at a\u00a0b\n",
    "[DLSS-NR] Created the e\u0301 feature (id 1, preset 2) at 1x\x1c2\n",
    "[DLSS-NR] Created the \u00b2\u2167 feature (id 1, preset 2) at \u3000x\n",
    "[DLSS-NR] Created the a\u203fb feature (id 1, preset 2) at x\x85y\n",
    "[DLSS-NR] Created the  feature (id 1, preset 2)",
    "[DLSS-NR] Created the Neural Uplift feature feature (id 1, preset 2) at ",
    "NVIDIA DLSS-NR evaluated (count=1)\nNVIDIA DLSS-NR evaluated (count=12345, x)\n",
    "NVIDIA DLSS-NR evaluated (count=\u0967\u0968)",
    "NVIDIA DLSS-NR skipped: no depth\r\nNVIDIA DLSS-NR skipped: \nNVIDIA DLSS-NR skipped: a\u2028b",
    "NVIDIA DLSS-NR skipped: x\x85y\x0bz",
    "",
    "nothing here",
]


def requests(base: Path, games: list[Path]):
    yield {"op": "consts"}
    for t in TEXTS:
        for rx in ("created", "evaluated", "skipped"):
            yield {"op": "findall", "re": rx, "text": t}
    for f in ("uplift", "neural", "", "UPLIFT", "neural ", 5, None, True, ["uplift"], {"a": 1}):
        yield {"op": "enable_key", "flavour": f}
    folders = _layouts(base)
    folders += [base / "layouts", base / "layouts" / "afile.txt", base / "nope"]
    extra = [str(base / "layouts" / "GtaLike") + "\\", str(base / "layouts" / "PortalLike").replace("\\", "/"),
             str(base / "layouts" / "GtaLike" / "." / "")]
    for gdir in games:
        folders.append(gdir)
        folders.append(gdir.parent)
    seen = set()
    for f in [str(x) for x in folders] + extra:
        if f in seen:
            continue
        seen.add(f)
        yield {"op": "find_runtime", "path": f}
        yield {"op": "is_remix_game", "path": f}
        yield {"op": "log_path", "path": f}
        t = remix.find_runtime(Path(f))
        if t is not None:
            yield {"op": "runtime_flavour", "path": str(t)}
            yield {"op": "conf_path", "game": f, "trex": str(t)}
            conf = remix.conf_path(Path(f), t)
            yield {"op": "ends_with_newline", "path": str(conf)}
            for key in ("rtx.neuralUplift.enable", "rtx.neuralRendering.enable",
                        "rtx.neuralUplift.bypassCallerCheck"):
                yield {"op": "option_set", "path": str(conf), "key": key}
    for bad in (5, None, ["x"]):
        for op in ("find_runtime", "is_remix_game", "log_path", "runtime_flavour"):
            yield {"op": op, "path": bad}
        yield {"op": "conf_path", "game": bad, "trex": "C:\\x\\.trex"}
        yield {"op": "conf_path", "game": "C:\\x", "trex": bad}
    for t in _flavours(base):
        yield {"op": "runtime_flavour", "path": str(t)}
    for game, trex in _conf_cases(base):
        yield {"op": "conf_path", "game": str(game), "trex": str(trex)}
    for game, trex in (("", ""), ("C:\\", "C:\\"), ("rel\\g", "rel\\g\\.trex"), ("x", ".trex"),
                       ("C:/a/b/", "C:/a/b/.trex/")):
        yield {"op": "conf_path", "game": game, "trex": trex}
        yield {"op": "log_path", "path": game}
    yield from _read_requests(base)
    yield from _write_requests(base, games)


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
import contextlib  # noqa: E402
import re  # noqa: E402

_BOM = b"\xef\xbb\xbf"


def _fx(p: str) -> str:
    return p.replace(os.sep + "__rs__" + os.sep, os.sep + "__fx__" + os.sep, 1)


def _line_re_fx(key):
    # remix-bom: a key right after a UTF-8 BOM is seen
    return re.compile(rb"^(?:\xef\xbb\xbf)?[ \t]*" + re.escape(key.encode("ascii")) + rb"[ \t]*=")


def _set_option_fx(conf, key, value="True"):
    conf = Path(conf)
    try:
        data = conf.read_bytes() if conf.is_file() else b""
    except OSError:
        return False
    nl = b"\r\n" if b"\r\n" in data else b"\n"
    pat = remix._line_re(key)
    new = f"{key} = {value}".encode("ascii")
    out, replaced = [], False
    for line in data.splitlines(keepends=True):
        if pat.match(line):
            if replaced:
                continue
            ending = line[len(line.rstrip(b"\r\n")):]          # remix-newline: no `or nl`
            out.append((_BOM if line.startswith(_BOM) else b"") + new + ending)  # remix-bom
            replaced = True
        else:
            out.append(line)
    if not replaced:
        if out and not out[-1].endswith((b"\n", b"\r")):
            out[-1] += nl
        out.append(new + nl)
    try:
        conf.parent.mkdir(parents=True, exist_ok=True)
        conf.write_bytes(b"".join(out))
    except OSError:
        return False
    return True


def _remove_option_fx(conf, key, had_final_newline=True):
    conf = Path(conf)
    try:
        data = conf.read_bytes() if conf.is_file() else b""
    except OSError:
        return False
    if not data:
        return False
    pat = remix._line_re(key)
    lines = data.splitlines(keepends=True)
    kept = [ln for ln in lines if not pat.match(ln)]
    if len(kept) == len(lines):
        return False
    out = b"".join(kept)
    if not had_final_newline:
        out = out.rstrip(b"\r\n")
    if lines[0].startswith(_BOM) and pat.match(lines[0]) and not out.startswith(_BOM):
        out = _BOM + out                                           # remix-bom
    try:
        conf.write_bytes(out)
    except OSError:
        return False
    return True


@contextlib.contextmanager
def _patched():
    old = remix._line_re, remix.set_option, remix.remove_option
    remix._line_re, remix.set_option, remix.remove_option = _line_re_fx, _set_option_fx, _remove_option_fx
    try:
        yield
    finally:
        remix._line_re, remix.set_option, remix.remove_option = old


def py_fixed(req):
    op = req.get("op")
    if op not in ("set_option", "remove_option", "option_set"):
        return None
    r = dict(req)
    if op != "option_set" and isinstance(req.get("path"), str):
        r["path"] = _fx(req["path"])
    with _patched():
        ans = py_answer(r)
    # the first-line BOM decides which finding a moved answer belongs to
    raw = r.get("path")
    bom = False
    if isinstance(raw, str):
        try:
            src = Path(_twin(req["path"]) if op != "option_set" else raw)
            bom = src.read_bytes().startswith(_BOM) or "bom" in raw
        except OSError:
            bom = "bom" in raw
    return {"id": "remix-bom" if bom else "remix-newline", "ans": ans}


def FIXED(base):
    out = []
    d = base / "fixproof"
    py, rs = _write_files(base, "fx_bom", _BOM + b"rtx.neuralUplift.enable = False\r\nb = 2\r\n")
    out.append({"id": "remix-bom", "req": {"op": "option_set", "path": str(rs), "key": KEYS[0]},
                "py": {"ok": False}, "rs": {"ok": True}})
    py, rs = _write_files(base, "fx_last", b"a = 1\nrtx.neuralUplift.enable = False")
    out.append({"id": "remix-newline", "req": {"op": "set_option", "path": str(rs), "key": KEYS[0]},
                "py": {"ok": [True, "a = 1\nrtx.neuralUplift.enable = True\n"]},
                "rs": {"ok": [True, "a = 1\nrtx.neuralUplift.enable = True"]}})
    del d
    return out
