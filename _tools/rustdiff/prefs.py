r"""core/prefs.py against the port: settings.json read, written and
recovered, the installs / Vulkan / OpenXR lists, and finding a local renodx
add-on.

Every question is a script run from a fresh start (no last-good copy) on
a settings file inside the side's own folder - <dir>\py here, <dir>\rs for
the probe - and the answer is each step's result plus every byte of every
file left behind. Both sides do their own setup steps, so neither reads
what the other wrote.
"""
from __future__ import annotations

import ctypes
import json
import os
import pathlib
import shutil
from pathlib import Path
from unittest import mock

from core import prefs

from . import touch

PID_TMP = f".{os.getpid()}.tmp"


# ---------------------------------------------------------------- helpers
# (the other modules of this port import these too)

def set_attrs(p: Path, ro=False, hidden=False) -> None:
    a = (1 if ro else 0) | (2 if hidden else 0)
    ctypes.windll.kernel32.SetFileAttributesW(str(p), a or 0x80)


def listing(side: Path) -> list:
    """Every file and folder under side: [relpath, hex] sorted."""
    out = []
    for root, dirs, files in os.walk(side):
        for d in dirs:
            rel = (Path(root) / d).relative_to(side).as_posix()
            out.append([rel + "/", ""])
        for f in files:
            p = Path(root) / f
            rel = p.relative_to(side).as_posix().replace(PID_TMP, ".PID.tmp")
            try:
                out.append([rel, p.read_bytes().hex()])
            except OSError:
                out.append([rel, "?"])
            set_attrs(p)
    out.sort()
    return out


def err(e: BaseException) -> dict:
    return {"err": type(e).__name__}


# ------------------------------------------------------------- the steps

def _call(s: dict):
    do = s["do"]
    d = s.get("d", "")
    if do == "load":
        return prefs.load()
    if do == "get":
        return prefs.get(s["key"], s.get("default"))
    if do == "set":
        return prefs.set_(s["key"], s["value"])
    if do == "save":
        return prefs.save(s["data"])
    if do in ("installs", "vulkan_games", "vulkan_games_or_none", "openxr_games"):
        return getattr(prefs, do)()
    if do in ("add_install", "drop_install", "add_vulkan_game", "drop_vulkan_game",
              "add_openxr_game", "drop_openxr_game"):
        return getattr(prefs, do)(d)
    if do == "launch_args":
        return prefs.launch_args(d)
    if do == "set_launch_args":
        return prefs.set_launch_args(d, s["text"])
    if do == "remember_renodx":
        return prefs.remember_renodx(Path(s["path"]) if s.get("path") else None)
    if do == "is_renodx":
        return prefs.is_renodx(Path(s["path"]))
    if do == "is_renodx_sf":
        return prefs.is_renodx_sf(Path(s["path"]))
    if do == "find_renodx":
        env = {k: v for k, v in os.environ.items() if k != "USERPROFILE"}
        if s.get("userprofile") is not None:
            env["USERPROFILE"] = s["userprofile"]
        home = Path(s["home"])
        with mock.patch.object(prefs, "app_dir", lambda: Path(s["app_dir"])), \
                mock.patch.object(pathlib.Path, "home", lambda *a: home), \
                mock.patch.dict(os.environ, env, clear=True):
            p, allc = prefs.find_renodx(sf=s.get("sf", False))
            return [str(p) if p else None, [str(x) for x in allc]]
    raise KeyError(do)


def _step(side: Path, s: dict):
    do = s["do"]
    try:
        if do == "raw":
            touch(side / s["path"], bytes.fromhex(s["hex"]))
            return None
        if do == "mkdir":
            (side / s["path"]).mkdir(parents=True, exist_ok=True)
            return None
        if do == "attr":
            set_attrs(side / s["path"], s.get("ro", False), s.get("hidden", False))
            return None
        if do == "fresh":
            prefs._good.clear()
            return None
    except OSError:
        return None
    try:
        v = _call(s)
    except Exception as e:      # an uncaught exception is an answer too
        return err(e)
    return {"ok": json.dumps(v)}


def py_answer(req: dict):
    if req["op"] == "default_file":
        return {"ok": str(prefs.FILE)}
    side = Path(req["dir"]) / "py"
    side.mkdir(parents=True, exist_ok=True)
    saved = prefs.FILE
    prefs.FILE = side / req["file"]
    prefs._good.clear()
    try:
        steps = [_step(side, s) for s in req["steps"]]
    finally:
        prefs.FILE = saved
        prefs._good.clear()
    return {"ok": {"steps": steps, "files": listing(side)}}


# ------------------------------------------------------------- questions

SETTINGS = "dlss5-autopilot/settings.json"


def raw(data, path=SETTINGS) -> dict:
    if isinstance(data, str):
        data = data.encode("utf-8")
    return {"do": "raw", "path": path, "hex": data.hex()}


def S(**kw) -> dict:
    return dict(kw)


def addon(path: Path, sf=False, wide=False, size=210_000, mz=True, body=b"RenoDX DLSS") -> Path:
    blob = (b"MZ" if mz else b"ZM") + b"\0" * 64 + body
    if sf:
        blob += "renodx-dlss.addon64".encode("utf-16-le") if wide else b"renodx-dlss.addon64"
    blob += b"\0" * max(0, size - len(blob))
    return touch(path, blob)


def renodx_tree(base: Path) -> dict:
    """App folder, home and a separate USERPROFILE with add-ons of both
    families, decoys, a junction to a folder already scanned, and set
    modified times (some equal) so the order is decided."""
    app = base / "app"
    home = base / "home"
    up = base / "profile"
    t = 1_700_000_000
    files = [
        (addon(app / "renodx" / "krish.addon64"), t + 50),
        (addon(app / "renodx" / "sf.ADDON64", sf=True), t + 40),
        (addon(app / "loose.addon64", sf=True, wide=True), t + 40),
        (addon(app / "renodx" / "small.addon64", size=1000), t + 90),
        (addon(app / "renodx" / "notmz.addon64", mz=False), t + 90),
        (addon(app / "renodx" / "feeder.addon64", body=b"DLSS5 feeder"), t + 90),
        (addon(home / "Downloads" / "dl.addon64"), t + 70),
        (addon(home / "Downloads" / ".addon64"), t + 10),
        (addon(home / "Downloads" / "pack" / "inpack.addon64", sf=True), t + 60),
        (addon(home / "Downloads" / ".hidden" / "skip.addon64"), t + 99),
        (addon(home / "Downloads" / "pack" / "deeper" / "two.addon64"), t + 99),
        (addon(home / "Desktop" / "desk.addon64"), t + 70),
        (addon(home / "Desktop" / "Unicode \u00d6l\u00fcm" / "\u00f6.addon64"), t + 20),
        (addon(up / "Downloads" / "prof.addon64", sf=True), t + 30),
        (addon(base / "elsewhere" / "remembered.addon64", sf=True), t + 1),
        (addon(base / "elsewhere" / "remembered5.addon64"), t + 1),
    ]
    (home / "Downloads" / "dir.addon64").mkdir(parents=True, exist_ok=True)
    touch(home / "Downloads" / "readme.txt", b"x")
    for p, m in files:
        os.utime(p, (m, m))
    try:
        import _winapi
        _winapi.CreateJunction(str(home / "Desktop"), str(home / "Downloads" / "deskjunction"))
    except Exception:
        pass
    return {"app_dir": str(app), "home": str(home), "userprofile": str(up),
            "remembered": str(base / "elsewhere" / "remembered.addon64"),
            "remembered5": str(base / "elsewhere" / "remembered5.addon64")}


def scripts(base: Path):
    """(file, steps) pairs."""
    F = SETTINGS
    # 3.0 launch arguments per game: set, read back under another spelling
    # of the folder, cleaned (control characters, length), cleared, and a
    # hand-broken launch_args value of every type
    yield F, [S(do="launch_args", d="C:\\Games\\X"),
              S(do="set_launch_args", d="C:/Games/X/", text="  -dx12\t-novid\n "),
              S(do="launch_args", d="c:\\games\\x"), S(do="launch_args", d="C:\\Games\\Y"),
              S(do="set_launch_args", d="C:\\Games\\Y", text="+connect \"a b\" \u00e7\x7f\x00"),
              S(do="set_launch_args", d="C:\\Games\\X", text="   "),
              S(do="launch_args", d="C:\\Games\\X"), S(do="load"),
              S(do="set_launch_args", d="C:\\Games\\Z", text="x" * 1030 + " y"),
              S(do="launch_args", d="C:\\Games\\Z"),
              S(do="set_launch_args", d="C:\\G\u0130", text=" \u2028a\u3000 ")]
    for text in ('{"launch_args": "x"}', '{"launch_args": [1]}', '{"launch_args": null}',
                 '{"launch_args": {"c:\\\\g": 5}}', '{"launch_args": {"c:\\\\g": " a\\nb "}}',
                 '{"launch_args": {"c:\\\\g": "a", "c:\\\\h": "b"}}'):
        yield F, [raw(text), S(do="launch_args", d="C:\\G"),
                  S(do="set_launch_args", d="C:\\H", text="-w"), S(do="load"),
                  S(do="set_launch_args", d="C:\\G", text=""), S(do="load")]
    yield F, [S(do="load"), S(do="get", key="x"), S(do="get", key="x", default=[1]),
              S(do="set", key="a", value=1), S(do="load"), S(do="get", key="a")]
    # every value type, unicode, floats that repr differently, nesting
    yield F, [S(do="set", key="v", value={"s": "\u00f6\u2028\U0001F600\t\"\\\x01\x7f", "f": [1e16, 1e-5, -0.0, 0.1 + 0.2, 1.5e300, 5e-324, 123456789.0],
                                          "i": [0, -1, 2 ** 62, 2 ** 64 - 1], "b": [True, False, None], "e": [[], {}], "n": {"a": {"b": {"c": [1]}}}}),
              S(do="set", key="", value="empty key"), S(do="set", key="\u00e7\u015f", value=1),
              S(do="load")]
    # a settings file written by hand and broken in every way
    for text in ("{bad", "", "   ", "[1, 2]", '"x"', "null", "5", '{"a": 1,}', '{"a": 1', "{'a': 1}",
                 '{"a": NaN, "b": Infinity, "c": -Infinity}', '{"a": 1}{"b": 2}', '{"a": 1} x',
                 '{"a": 1, "a": 2, "b": 3, "a": 4}', '{"a": "\\ud800"}', '{"a": "\\udc80x", "b": "\\ud83d\\ude00"}',
                 '{"a": "\\uZZZZ"}', '{"a": "\\q"}', '{"a": "tab\there"}', '{"a": 1e400, "b": -1e400, "c": 1e-400}',
                 '{"a": 123456789012345678901234567890, "b": -0, "c": 1E5, "d": 1.0e+2, "e": -0.0}',
                 '{"a": 01}', '{"a": .5}', '{"a": -}', '{"a": tru}', '{"a": [1 2]}', ' \r\n{"a"\r\n:\r\n1}\r\n ',
                 '{"installs": "abc"}', '{"installs": {"x": 1, "y": 2}}', '{"installs": 5}', '{"installs": true}',
                 '{"installs": [1, "a", null, true, 1.5, [1, "x"], {"a": 1}, 1e16, "it\'s", "\\u00e9"]}',
                 '{"installs": null}', '{"installs": []}', '{"installs": 0}', '{"installs": 1.5}',
                 '{"vulkan_games": "C:\\\\g"}', '{"vulkan_games": ["C:\\\\g", 1, null, "C:\\\\h"]}',
                 '{"vulkan_games": null, "openxr_games": {"a": 1}}', '{"renodx_local": 5}',
                 '{"renodx_local": ["x"]}', '{"renodx_local": ""}', '{"renodx_local": true}'):
        yield F, [raw(text), S(do="load"), S(do="get", key="a"), S(do="installs"),
                  S(do="vulkan_games"), S(do="vulkan_games_or_none"), S(do="openxr_games"),
                  S(do="set", key="z", value=[1]), S(do="load"), S(do="get", key="z")]
    for data in (b"\xef\xbb\xbf{\"a\": 1}", "{\"a\": 1}".encode("utf-16"), b"{\"a\": \"\xff\"}",
                 b"{\"a\": \"\xc3\"}", b"{\"a\": 1}\x00", b"\x00" * 10):
        yield F, [raw(data), S(do="load"), S(do="set", key="z", value=2), S(do="load")]
    # last good copy: read once, then broken, then set
    yield F, [raw('{"keep": [1, 2], "x": "y"}'), S(do="load"), raw("{trunc"),
              S(do="load"), S(do="get", key="keep"), S(do="set", key="n", value=1), S(do="load")]
    yield F, [raw('{"keep": 1}'), S(do="load"), raw("[1]"), S(do="load"), S(do="fresh"),
              S(do="load"), S(do="set", key="n", value=1)]
    yield F, [S(do="save", data=[1, 2]), S(do="load"), S(do="set", key="a", value=1), S(do="get", key="a")]
    yield F, [S(do="save", data="text"), S(do="load"), S(do="set", key="a", value=1)]
    yield F, [S(do="save", data=None), S(do="load"), S(do="set", key="a", value=1)]
    yield F, [S(do="save", data={"a": {"b": [1, {"c": None}]}}), S(do="load")]
    # lone surrogate: loads fine, cannot be written back (UnicodeEncodeError)
    yield F, [raw('{"a": "\\udc80"}'), S(do="load"), S(do="set", key="b", value=1), S(do="load"),
              S(do="set", key="a", value="fixed"), S(do="load")]
    # nesting: fine at 1500, RecursionError far past the limit
    yield F, [raw('{"a": ' + "[" * 1500 + "]" * 1500 + "}"), S(do="load"), S(do="set", key="b", value=1)]
    yield F, [raw('{"a": ' + "[" * 5000 + "]" * 5000 + "}"), S(do="load"), S(do="set", key="b", value=1)]
    for n in (2997, 2998):  # the limit is 2998 levels, the outer dict included
        yield F, [raw('{"a": ' + "[" * n + "]" * n + "}"), S(do="load"), S(do="set", key="b", value=1)]
    yield F, [raw('{"a": ' + "[" * 100000), S(do="get", key="a")]
    yield F, [raw('{"a": ' + "1" * 4300 + "}"), S(do="load")]
    yield F, [raw('{"a": ' + "1" * 4301 + "}"), S(do="load"), S(do="set", key="b", value=1)]
    # huge: two megabytes of keys
    big = "{" + ", ".join(f'"k{i}": {i}' for i in range(120_000)) + "}"
    yield F, [raw(big), S(do="get", key="k119999"), S(do="set", key="k5", value="x"), S(do="get", key="k5")]
    # the file is a folder, read-only, hidden; its folder is a file
    yield F, [S(do="mkdir", path=F), S(do="load"), S(do="set", key="a", value=1), S(do="load")]
    yield F, [raw('{"a": 1}'), S(do="attr", path=F, ro=True), S(do="load"),
              S(do="set", key="b", value=2), S(do="load"), S(do="set", key="c", value=3)]
    yield F, [raw('{"a": 1}'), S(do="attr", path=F, hidden=True), S(do="set", key="b", value=2), S(do="load")]
    yield "blocker/settings.json", [raw("x", "blocker"), S(do="load"), S(do="set", key="a", value=1),
                                    S(do="installs")]
    yield "settings.json", [S(do="set", key="a", value=1), S(do="load")]
    yield "deep/er/than/that/settings.json", [S(do="set", key="a", value=1)]
    # the lists
    yield F, [S(do="installs"), S(do="add_install", d="C:\\Games\\A"), S(do="add_install", d="C:\\Games\\A"),
              S(do="add_install", d="c:\\games\\a"), S(do="add_install", d="C:\\Games\\\u00d6"),
              S(do="installs"), S(do="drop_install", d="C:\\Games\\A"), S(do="drop_install", d="nope"),
              S(do="installs"),
              S(do="add_vulkan_game", d="C:\\V"), S(do="add_vulkan_game", d="C:\\V"),
              S(do="add_vulkan_game", d="C:\\W"), S(do="vulkan_games"), S(do="vulkan_games_or_none"),
              S(do="drop_vulkan_game", d="C:\\V"), S(do="drop_vulkan_game", d="C:\\V"),
              S(do="add_openxr_game", d="C:\\X"), S(do="openxr_games"), S(do="drop_openxr_game", d="C:\\X"),
              S(do="drop_openxr_game", d="C:\\X"), S(do="load")]
    yield F, [raw('{"installs": [1, "1", null]}'), S(do="add_install", d="1"), S(do="add_install", d="None"),
              S(do="add_install", d="2"), S(do="drop_install", d="1"), S(do="load")]
    yield F, [raw('{"installs": "ab"}'), S(do="add_install", d="c"), S(do="load")]
    yield F, [raw('{"installs": 7}'), S(do="add_install", d="c"), S(do="drop_install", d="c"), S(do="load")]
    yield F, [raw('{"vulkan_games": [1, 1.0, true, "1", "C:\\\\g"]}'), S(do="add_vulkan_game", d="1"),
              S(do="drop_vulkan_game", d="C:\\g"), S(do="add_openxr_game", d="q"), S(do="load")]
    yield F, [raw('{"vulkan_games": {"C:\\\\g": 1}}'), S(do="add_vulkan_game", d="C:\\g"), S(do="load")]
    yield F, [raw("{broken"), S(do="vulkan_games_or_none"), S(do="vulkan_games"),
              S(do="drop_vulkan_game", d="x"), S(do="load")]
    yield F, [S(do="remember_renodx", path="C:/x/y.addon64"), S(do="get", key="renodx_local"),
              S(do="remember_renodx", path=None), S(do="get", key="renodx_local", default="d"), S(do="load")]
    # renodx add-ons
    tree = renodx_tree(base / "renodx")
    for sf in (False, True):
        for up in (tree["userprofile"], None, tree["home"]):
            r = dict(tree, userprofile=up)
            # add-ons lie in the app folder, Downloads and the Desktop:
            # none of them is used unless it was picked (Moon Sweepers)
            yield F, [dict(r, do="find_renodx", sf=sf)]
        for saved in (tree["remembered"], tree["remembered5"], tree["remembered"].replace("\\", "/").upper(),
                      str(Path(tree["app_dir"]) / "renodx" / "krish.addon64"),
                      str(Path(tree["app_dir"]) / "renodx" / "sf.ADDON64"),
                      tree["remembered"] + ".missing", tree["app_dir"]):
            yield F, [S(do="remember_renodx", path=saved), dict(tree, do="find_renodx", sf=sf)]
        for text in ('{"renodx_local": 5}', '{"renodx_local": ""}', '{"renodx_local": [1]}',
                     '{"renodx_local": null}', '{"renodx_local": 0}'):
            yield F, [raw(text), dict(tree, do="find_renodx", sf=sf)]
    empty = base / "renodx-empty"
    empty.mkdir(parents=True, exist_ok=True)
    yield F, [S(do="find_renodx", app_dir=str(empty / "none"), home=str(empty / "nohome"), userprofile=None, sf=False)]
    for p in Path(tree["app_dir"]).rglob("*"):
        yield F, [S(do="is_renodx", path=str(p)), S(do="is_renodx_sf", path=str(p))]
    yield F, [S(do="is_renodx", path=str(base / "missing.addon64"))]


def requests(base: Path, games: list[Path]):
    yield {"op": "default_file"}
    for n, (file, steps) in enumerate(scripts(base)):
        d = base / f"s{n:03d}"
        yield {"op": "script", "dir": str(d), "file": file, "steps": steps}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
import re as _re  # noqa: E402
import types as _types  # noqa: E402

_SURR = _re.compile("[\ud800-\udfff]")


def _dumps_fixed(*a, **kw):
    """prefs-surrogate: core/'s dumps with each lone surrogate as its escape."""
    return _SURR.sub(lambda m: "\\u%04x" % ord(m.group()), json.dumps(*a, **kw))


def py_fixed(req):
    if req.get("op") != "script":
        return None
    side = Path(req["dir"]) / "py"
    if side.exists():
        import rust_diff
        rust_diff.wipe(side)
    old = prefs.json
    prefs.json = _types.SimpleNamespace(loads=json.loads, dumps=_dumps_fixed)
    try:
        return {"id": "prefs-surrogate", "ans": py_answer(req)}
    finally:
        prefs.json = old


def FIXED(base):
    req = {"op": "script", "dir": str(base / "fixs"), "file": SETTINGS,
           "steps": [raw('{"a": "\\udc80"}'), S(do="set", key="b", value=1), S(do="load")]}
    folder = [["dlss5-autopilot/", ""]] if SETTINGS.startswith("dlss5-autopilot/") else []
    lone = '{"a": "\\udc80"}'
    return [{"id": "prefs-surrogate", "req": req,
             "py": {"ok": {"steps": [None, {"err": "UnicodeEncodeError"}, {"ok": lone}],
                           # and an empty .tmp left behind by the failed write
                           "files": folder + [[SETTINGS, lone.encode().hex()],
                                              [SETTINGS + ".PID.tmp", ""]]}},
             "rs": {"ok": {"steps": [None, {"ok": "null"}, {"ok": '{"a": "\\udc80", "b": 1}'}],
                           "files": folder + [[SETTINGS, b'{\r\n  "a": "\\udc80",\r\n  "b": 1\r\n}'.hex()]]}}}]
