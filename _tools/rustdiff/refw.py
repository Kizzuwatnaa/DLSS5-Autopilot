r"""core/refw.py against the port: picking REFramework.zip out of the
nightly release (and out of github.com's pages when the API is down),
recognising REFramework's dinput8.dll, and install's backup decision -
a foreign dinput8.dll is kept once, REFramework's own never.

install() runs in each request's scratch folder on the fake network;
is_reframework() also reads every dinput8.dll in this machine's game
folders (read only).
"""
from __future__ import annotations

import io
import json
import zipfile
from pathlib import Path

from core import refw

from .net import E, _ok, _x, run
from .sources import GH, J, assets_page, latest, rel

REPO = "praydog/REFramework-nightly"


def py_answer(req: dict):
    op = req["op"]

    def go():
        if op == "resolve":
            return list(refw.resolve())
        if op == "is_reframework":
            return refw.is_reframework(Path(req["path"]))
        if op == "install":
            lines = []
            w = refw.install(Path(req["dir"]) / req["exe_dir"], log=lines.append)
            return [w, lines]
        raise AssertionError(op)
    return run(req, go)


def _zip(members: dict) -> str:
    b = io.BytesIO()
    with zipfile.ZipFile(b, "w") as z:
        for n, data in members.items():
            z.writestr(n, data, compress_type=zipfile.ZIP_DEFLATED)
    return b.getvalue().hex()


def requests(base: Path, games: list[Path]):
    n = 0

    def d():
        nonlocal n
        n += 1
        return str(base / f"r{n}")

    big_rf = b"MZ" + b"\0" * (1 << 20) + b"REFramework"
    small_rf = b"MZ REFramework"
    big_other = b"MZ" + b"\1" * (1 << 20)
    for name, data in (("big_rf.dll", big_rf), ("small_rf.dll", small_rf), ("big_other.dll", big_other),
                       ("edge.dll", b"REFramewor" + b"\0" * ((1 << 20) - 10) + b"k"),
                       ("exact.dll", b"\0" * ((1 << 20) - 11) + b"REFramework"),
                       ("under.dll", b"\0" * ((1 << 20) - 12) + b"REFramework"),
                       ("mid.dll", b"MZ" + b"\0" * 700_000 + b"REFramework")):
        p = base / "files" / name
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(data)
        yield {"op": "is_reframework", "path": str(p)}
    yield {"op": "is_reframework", "path": str(base / "files")}
    yield {"op": "is_reframework", "path": str(base / "missing.dll")}
    for g in games:
        for p in list(g.glob("dinput8.dll")) + list(g.glob("*/dinput8.dll")):
            yield {"op": "is_reframework", "path": str(p)}

    url = f"{GH}/{REPO}/releases/download/nightly-01234/REFramework.zip"
    good = rel(REPO, "nightly-01234", ["RE2.zip", "REFramework.zip", "REFramework.zip"])
    answers = [J(good), J(rel(REPO, "n2", ["REFRAMEWORK.ZIP"])), J(rel(REPO, "n3", ["RE9.zip"])),
               J({"assets": [{"browser_download_url": "x"}, {"name": "REFramework.zip",
                                                             "browser_download_url": url}]}),
               J({"tag_name": 5, "assets": [{"name": 7}]}), J({"tag_name": "t", "assets": [{"name": "REFramework.zip"}]}),
               J([]), J("s"), J({"tag_name": "t", "assets": ["x"]}), J({"tag_name": None, "assets": None}),
               _x(E("HTTPError", "rate limit", code=403)), _ok("<html>")]
    pages = {f"{GH}/{REPO}/releases/latest": latest(REPO, "nightly-9"),
             f"{GH}/{REPO}/releases/expanded_assets/nightly-9": assets_page(REPO, "nightly-9",
                                                                             ["REFramework.zip", "x.zip"])}
    for a in answers:
        yield {"op": "resolve", "dir": d(), "net": {refw.API: a}}
        yield {"op": "resolve", "dir": d(), "net": {refw.API: a, **pages}}

    zgood = _zip({"REFramework/dinput8.dll": big_rf, "REFramework/readme.txt": b"r"})
    zflat = _zip({"DINPUT8.DLL": b"MZ flat"})
    zmissing = _zip({"other.dll": b"MZ"})
    games_setups = [
        [],
        [{"path": "game/dinput8.dll", "text": "MZ the game's own"}],
        [{"path": "game/dinput8.dll", "hex": big_rf.hex()}],
        [{"path": "game/dinput8.dll", "text": "MZ mine"},
         {"path": "game/dinput8.dll.dlss5-autopilot-backup", "text": "older backup"}],
        [{"path": "game/dinput8.dll", "dir": True}],
        [{"path": "game/x.exe", "text": "MZ"}],
    ]
    for zhex in (zgood, zflat, zmissing, "3c68746d6c3e"):
        for s in games_setups:
            yield {"op": "install", "dir": d(), "exe_dir": "game", "setup": s,
                   "net": {refw.API: J(good), url: _ok(hx=zhex, headers={"Content-Length": str(len(zhex) // 2)})}}
    for a in answers[3:]:
        yield {"op": "install", "dir": d(), "exe_dir": "game", "setup": games_setups[1],
               "net": {refw.API: a, url: _ok(hx=zgood), "x": _ok(hx=zgood)}}
    # the zip is already in the cache under the tag's name
    yield {"op": "install", "dir": d(), "exe_dir": "game", "net": {refw.API: J(good)},
           "setup": [{"path": "cache/REFramework_nightly-01234.zip", "hex": zgood}]}
    yield {"op": "install", "dir": d(), "exe_dir": "missing/sub", "net": {refw.API: J(good), url: _ok(hx=zgood)}}
