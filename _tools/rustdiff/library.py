r"""core/library.py against the port: library.json written and read back,
each side in its own folder.

save() is fed what the GUI hands it and what it should not (a name that is
bytes, rows that are not tuples, a cache folder that is a file, a cache
that is read-only or a folder); load() is fed what an older build, a hand
edit or a half-written file leaves (wrong schema, version or card, a BOM,
UTF-16, entries of the wrong type, rows that are a list, stamps that no
longer match) plus every round trip: save, change a file on disk, load.
The live half round-trips this machine's scanned library.
"""
from __future__ import annotations

import json
from pathlib import Path

from core import games, library

from . import make_pe
from .games import game_json, game_of, gl, run, side_answer, world

_DEFAULT = library.FILE


def _rows(v):
    return {(r[0], r[1]): (tuple(r[2]) if isinstance(r[2], list) else r[2]) for r in v or []}


def _loaded(v):
    if v is None:
        return None
    out, rows, changed = v
    return [gl(out), [[f, e, list(r) if r is not False else False] for (f, e), r in rows.items()],
            [next(i for i, g in enumerate(out) if g is c) for c in changed]]


def _call(req: dict, progress):
    op = req["op"]
    if op == "save":
        library.save([game_of(g) for g in req.get("games") or []], _rows(req.get("rows")),
                     req.get("version", ""), req.get("sm"))
        return None
    if op == "load":
        return _loaded(library.load(req.get("version", ""), req.get("sm")))
    if op == "roundtrip":
        library.save([game_of(g) for g in req.get("games") or []], _rows(req.get("rows")),
                     req.get("version", ""), req.get("sm"))
        return _loaded(library.load(req.get("version", ""), req.get("sm")))
    if op == "forget":
        library.forget()
        return None
    if op == "stamp":
        return library._stamp(game_of(req["game"]))
    if op == "from_json":
        return game_json(library._from_json(req["d"]))
    if op == "to_json":
        g = game_of(req["game"])
        if isinstance(g.name, bytes):
            library._to_json(g)
            return "bytes"
        return json.loads(json.dumps(library._to_json(g)))
    if op == "file":
        return str(library.FILE)
    raise KeyError(op)


def py_answer(req: dict):
    def answer(r):
        saved = library.FILE
        if r.get("lib"):
            library.FILE = Path(r["lib"])
        try:
            return run(r, lambda progress: _call(r, progress))
        finally:
            library.FILE = saved
    if req.get("dir"):
        return side_answer(req, answer)
    return answer(req)


# ------------------------------------------------------------- fixtures

def _entry(folder, exe=None, stamp=None, **kw):
    d = {"name": kw.pop("name", "G"), "folder": folder, "exe": exe, "bitness": 64, "api": "DX11",
         "api_why": "imports d3d11.dll", "api_detected": "DX11", "source": "Steam", "candidates": [exe] if exe else [],
         "error": "", "exe_warning": "", "install_root": None, "kind": "game", "stamp": stamp or [None, None, None]}
    d.update(kw)
    return d


def requests(base: Path, game_folders: list[Path]):
    side = str(base / "side")
    lib = "{side}\\cache\\library.json"
    fx = base / "fx"
    make_pe(fx / "A" / "a.exe", imports=["d3d11.dll"])
    make_pe(fx / "B" / "Bin" / "b.exe", imports=["d3d12.dll"])
    make_pe(fx / "Emu" / "pcsx2-qt.exe")
    (fx / "Empty").mkdir(parents=True, exist_ok=True)
    A, B = str(fx / "A"), str(fx / "B")
    prefs_file = base / "settings.json"
    prefs_file.write_text(json.dumps({"api_override": {A.lower(): "DX9"},
                                      "bitness_override": {B.lower(): 32}}), encoding="utf8")
    pr = str(prefs_file)
    yield {"op": "file"}

    # save, then load: what the GUI hands over
    specs = [
        {"name": "A", "folder": A, "exe": str(fx / "A" / "a.exe"), "source": "Steam", "bitness": 64, "api": "DX11",
         "candidates": [str(fx / "A" / "a.exe")]},
        {"name": "B \u00f6\u4e2d", "folder": B, "exe": str(fx / "B" / "Bin" / "b.exe"), "install_root": str(fx / "B" / "Bin"),
         "exe_warning": "protected", "api_detected": "DX12"},
        {"name": "Emu", "folder": str(fx / "Emu"), "exe": str(fx / "Emu" / "pcsx2-qt.exe"), "source": "Emulator",
         "emu": "pcsx2"},
        {"name": "Empty", "folder": str(fx / "Empty"), "error": "no executable found"},
        {"name": "Gone", "folder": str(fx / "Gone"), "exe": str(fx / "Gone" / "x.exe")},
        {"name": "Same", "folder": str(fx / "A" / "sub"), "exe": str(fx / "A" / "a.exe"), "source": "Manual"},
        {"name": "Video", "folder": A, "exe": str(fx / "A" / "a.exe"), "kind": "video"},
    ]
    rowsets = [[], [[A, str(fx / "A" / "a.exe"), [1, "x", None]], [str(fx / "Empty"), "None", False]],
               [[A, str(fx / "A" / "a.exe"), "ab"]], [[A, str(fx / "A" / "a.exe"), {"k": 1}]],
               [[A, str(fx / "A" / "a.exe"), 5]], [[A, str(fx / "A" / "a.exe"), None]],
               [[A, str(fx / "A" / "a.exe"), True]], [[A, "x", []], [A, "x", [2]]]]
    for rows in rowsets:
        for sm in (89, None, "89", 8.9):
            for vs in (specs, specs[:1], specs[2:3], specs[3:5], []):
                yield {"op": "roundtrip", "games": vs, "rows": rows, "version": "2.1.1", "sm": sm,
                       "dir": side, "lib": lib, "prefs": pr}
    for g in specs:
        yield {"op": "stamp", "game": g}
        yield {"op": "to_json", "game": g}
    # names and fields that are not what save() expects
    odd = [dict(specs[0], name={"bytes": "41ff"}), dict(specs[0], name=5), dict(specs[0], bitness="64"),
           dict(specs[0], folder=A + "\x00x"), dict(specs[0], api=[1])]
    for g in odd:
        yield {"op": "save", "games": [g], "rows": [], "version": "v", "sm": 1, "dir": side, "lib": lib, "prefs": pr}
        yield {"op": "roundtrip", "games": [g], "rows": [], "version": "v", "sm": 1, "dir": side, "lib": lib,
               "prefs": pr}
        yield {"op": "stamp", "game": g}
    # where the cache cannot go
    for files, attrs, where in (([["cache", "00"]], [], lib),
                                ([["cache/library.json", "7b7d"]], [["cache/library.json", True, False]], lib),
                                ([["cache/library.json/", ""]], [], lib),
                                ([["cache/library.json", "7b7d"]], [["cache/library.json", False, True]], lib),
                                ([], [], "{side}\\deep\\er\\library.json"),
                                ([], [], "{side}\\noext")):
        yield {"op": "save", "games": specs[:2], "rows": rowsets[1], "version": "v", "sm": 1, "dir": side,
               "lib": where, "files": files, "attrs": attrs, "prefs": pr}
        yield {"op": "forget", "dir": side, "lib": where, "files": files, "attrs": attrs}
    # what load() finds on disk
    good = {"schema": 2, "app_version": "v", "sm": 89, "games": [_entry(A, str(fx / "A" / "a.exe"))],
            "rows": {f"{A}\x00{fx / 'A' / 'a.exe'}": [1, 2]}}
    bodies = [
        good, dict(good, schema=2.0), dict(good, schema=True), dict(good, schema="2"), dict(good, schema=1),
        dict(good, app_version="w"), dict(good, sm=89.0), dict(good, sm=None), dict(good, sm="89"),
        dict(good, games=[]), dict(good, games=None), dict(good, games="ab"), dict(good, games=5),
        dict(good, games={"k": 1}), dict(good, games=[1]), dict(good, games=[{"folder": A}]),
        dict(good, games=[{"name": "x", "folder": 5}]), dict(good, games=[{"name": "x"}]),
        dict(good, games=[_entry(A, 5)]), dict(good, games=[_entry(A, "", candidates="ab")]),
        dict(good, games=[_entry(A, None, candidates=[1])]), dict(good, games=[_entry(A, None, candidates={"c": 1})]),
        dict(good, games=[_entry(A, None, install_root=7)]), dict(good, games=[_entry(A, None, install_root=B)]),
        dict(good, games=[_entry(str(fx / "Gone"))]), dict(good, games=[_entry(A, None, stamp=5)]),
        dict(good, games=[_entry(A, None, stamp="ab")]), dict(good, games=[_entry(A, None, stamp=[[0, 0]])]),
        dict(good, games=[_entry(A, None, stamp=[None, [0, 0], None])]),
        dict(good, games=[_entry(A, None, stamp=[None, 5, None])]),
        dict(good, games=[_entry(B, str(fx / "B" / "Bin" / "b.exe"), exe_warning="p", api_detected="")]),
        dict(good, games=[_entry(B, None, exe_warning=1, api_detected="DX12")]),
        dict(good, games=[_entry(A, None, name=None, api=None, api_why=0, source=[], kind="", error=None)]),
        dict(good, games=[_entry(A, str(fx / "A" / "a.exe")), _entry(A + "\\", str(fx / "A" / "A.EXE"), source="X")]),
        dict(good, games=[_entry(str(fx / "Emu"), str(fx / "Emu" / "pcsx2-qt.exe"))]),
        dict(good, rows=[1]), dict(good, rows="x"), dict(good, rows=None), dict(good, rows={"a": 5}),
        [good], "x", None, 5,
    ]
    # entries whose stamp still matches: their rows are read
    exe_a = str(fx / "A" / "a.exe")
    st = library._stamp(games.Game(name="G", folder=Path(A), exe=Path(exe_a)))
    key = f"{A}\x00{exe_a}"
    for r in ([1, 2], "ab", {"k": 1}, 5, True, False, None, [], 2.5):
        bodies.append(dict(good, games=[_entry(A, exe_a, stamp=st)], rows={key: r}))
    bodies.append(dict(good, games=[_entry(A, exe_a, stamp=st), _entry(A, exe_a, stamp=st, source="Epic")],
                       rows={key: [9]}))
    bodies.append(dict(good, games=[_entry(A, exe_a, stamp=[list(x) if x else x for x in st] + [None])]))
    bodies.append(dict(good, games=[_entry(A, exe_a, stamp=[[float(st[0][0]), st[0][1]], st[1], None])],
                       rows={key: [3]}))
    bodies.append(dict(good, games=[_entry(A, exe_a, stamp=st)], rows=[1]))
    for body in bodies:
        raw = json.dumps(body).encode()
        for data in (raw, b"\xef\xbb\xbf" + raw, json.dumps(body).encode("utf-16"), raw[: len(raw) // 2],
                     raw.replace(b"\\u0000", b"\\u0000")):
            for vs, sm in (("v", 89), ("v", 89.0), ("w", 89), ("v", None)):
                yield {"op": "load", "version": vs, "sm": sm, "dir": side, "lib": lib, "prefs": pr,
                       "files": [["cache/library.json", data.hex()]]}
                if data is not raw:
                    break
    for data in (b"", b"\xff\xfe\x00", b"[" * 5000, b'{"schema": 2, "app_version": "v", "sm": 1, "games": ' + b"[" * 5000):
        yield {"op": "load", "version": "v", "sm": 1, "dir": side, "lib": lib, "prefs": pr,
               "files": [["cache/library.json", data.hex()]]}
    yield {"op": "load", "version": "v", "sm": 1, "dir": side, "lib": lib, "prefs": pr}
    for d in [b for b in bodies if isinstance(b, dict)]:
        for e in d.get("games") or [] if isinstance(d.get("games"), list) else []:
            yield {"op": "from_json", "d": e, "prefs": pr}

    # this machine: scan, save, load
    with world({}):
        live = games.scan_all()
    vs = [game_json(g) for g in live]
    for v in vs:
        v["name"] = v["name"] if isinstance(v["name"], str) else "x"
    rows = [[v["folder"], v["exe"] or "None", [1, 2, "r"]] for v in vs[::2]]
    yield {"op": "roundtrip", "games": vs, "rows": rows, "version": "2.1.1", "sm": 89, "dir": side, "lib": lib}
    yield {"op": "roundtrip", "games": vs[::-1], "rows": rows, "version": "2.1.1", "sm": None, "dir": side, "lib": lib}
    for v in vs:
        yield {"op": "stamp", "game": v}
        yield {"op": "to_json", "game": v}
    for d in game_folders:
        yield {"op": "stamp", "game": {"name": "x", "folder": str(d)}}
