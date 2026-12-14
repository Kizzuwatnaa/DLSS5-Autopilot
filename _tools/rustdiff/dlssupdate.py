r"""core/dlssupdate.py against the port.

Every question rebuilds its own folder: a game root g/ with runtimes copied
from a fixture library (hand-made 64/32-bit PEs carrying a VS_VERSION_INFO,
so pe.file_version reads them through Windows' own version API), records
of every shape, DLSS 5 install records and backups, the net cache already
holding the "download" (so nothing is fetched) or not (the fake network
refuses). Sequences (update -> a launcher puts the old file back -> settle
-> restore, ...) run in one folder. Compared: the Report, the entries, the
log, the record text, every file left (name, size, hash) and how many
requests went out. The settings file and both net caches live in the
folder; the clock is fixed.
"""
from __future__ import annotations

import json
import os
import shutil
import sys
import time
import urllib.request
from pathlib import Path
from types import SimpleNamespace

from core import dlss, dlssupdate as du, log, net, prefs, sources, watch

from . import make_pe
from .games import game_of
from .net import FakeNet, listing
from .sources import latest

CLOCK = 1.7e9


def _clear(d: Path):
    import ctypes
    for root, dirs, files in os.walk(d):
        for n in dirs + files:
            ctypes.windll.kernel32.SetFileAttributesW(str(Path(root) / n), 0x80)


def setup(req) -> Path | None:
    import ctypes
    d = req.get("dir")
    if not d:
        return None
    d = Path(d)
    if d.exists():
        _clear(d)
    shutil.rmtree(d, ignore_errors=True)
    d.mkdir(parents=True, exist_ok=True)
    for it in req.get("setup", []):
        p = d / it["path"]
        if it.get("dir"):
            p.mkdir(parents=True, exist_ok=True)
        else:
            p.parent.mkdir(parents=True, exist_ok=True)
            if "copy" in it:
                shutil.copyfile(it["copy"], p)
            elif "hex" in it:
                p.write_bytes(bytes.fromhex(it["hex"]))
            else:
                p.write_bytes(it.get("text", "").encode("utf-8"))
        if it.get("attrs"):
            ctypes.windll.kernel32.SetFileAttributesW(str(p), it["attrs"])
    return d


def _j(t):
    return json.loads(t) if isinstance(t, str) else None


def _rep(r):
    return {"done": r.done, "skipped": r.skipped, "notes": r.notes, "error": r.error, "refused": r.refused,
            "ok": r.ok}


def _entries(v):
    return [dict(e.to_json(), path=str(e.path)) for e in v]


def _res(fn):
    try:
        return {"ok": fn()}
    except Exception as e:
        return {"err": type(e).__name__}


def _step(op, st, g):
    fams = _j(st.get("families"))
    cat = _j(st.get("catalog"))
    if op == "load_record":
        return _res(lambda: json.dumps(du.load_record(g)))
    if op == "scan":
        return _res(lambda: _entries(du.scan(g, fresh=st.get("fresh", False))))
    if op == "scan_newest":
        def f():
            v = du.scan(g)
            n = du.newest(cat)
            return {"entries": _entries(v), "outdated": [du.outdated(e, n.get(e.family)) for e in v]}
        return _res(f)
    if op == "settle":
        return _res(lambda: du.settle(g))
    if op == "update":
        return _res(lambda: _rep(du.update(g, families=fams, build=st.get("build"),
                                          allow_anticheat=st.get("allow_anticheat", False), catalog=cat)))
    if op == "restore":
        return _res(lambda: _rep(du.restore(g, families=fams)))
    if op == "newest":
        out = []
        for c, refresh in st["calls"]:
            out.append(_res(lambda: json.dumps(du.newest(_j(c), refresh=refresh))))
        return {"ok": out}
    if op == "held":
        out = []
        for s in st["steps"]:
            gg = game_of(s["game"])
            if s["do"] == "set":
                out.append(_res(lambda: du.set_held(gg, s.get("on", False))))
            else:
                out.append({"ok": du.held(gg)})
        return {"ok": out}
    if op == "info":
        return {"ok": {"ac": list(du.anticheat_info(g)), "running": du.running(g),
                       "probe": du._probe_write(Path(st["folder"])).replace(st.get("dir") or "\0", "{dir}"),
                       "hint": du.games_hint(Path(st["folder"]))}}
    if op == "text":
        return {"ok": {"number": du._number(st["v"]), "posix": __import__("posixpath").normpath(st["v"] or ""),
                       "rel": du._rel(Path(st["folder"]), Path(st["v"])), "key": du._key(Path(st["v"]))}}
    if op == "cache":
        def f():
            before = du.load_cache()
            if st.get("save") is not None:
                du.save_cache(_j(st["save"]))
            return [json.dumps(before), json.dumps(du.load_cache())]
        return _res(f)
    raise KeyError(op)


def py_answer(req: dict):
    d = setup(req)
    fake = FakeNet(req.get("net"), req.get("default"))
    logged = []
    procs = [watch.Proc(int(v[0]), int(v[1]), v[2], v[3]) for v in req.get("procs") or []]
    saved = (urllib.request.urlopen, time.sleep, net.CACHE, sources._API_CACHE, sources.last_fallback,
             sources._CATALOG_CACHE, sources._NVIDIA_CACHE, prefs.FILE, du.time, watch.procs, log.write,
             log.exception)
    urllib.request.urlopen = fake.urlopen
    time.sleep = fake.sleep
    base = d if d is not None else Path(".")
    net.CACHE, sources._API_CACHE = base / "cache", base / "api"
    sources.last_fallback = sources._CATALOG_CACHE = sources._NVIDIA_CACHE = None
    prefs.FILE = base / "settings.json"
    prefs._good.clear()
    du.time = SimpleNamespace(time=lambda: req.get("clock", CLOCK))
    du._NEWEST = {}
    dlss.forget_walk()
    watch.procs = lambda: list(procs)
    log.write = lambda text, level="info": logged.append([level, text])
    log.exception = lambda where, exc=None: logged.append(
        ["ERROR", f"{where}\n{type(exc or sys.exc_info()[1]).__name__}"])
    try:
        g = game_of(req["game"]) if "game" in req else game_of({"folder": "", "name": "x"})
        if req.get("prewalk"):
            dlss.walked(Path(g.folder), Path(g.install_dir), tuple(dlss.DLSS_FILES))
        op = req["op"]
        if op == "seq":
            out = []
            for st in req["steps"]:
                o = st["do"]
                if o == "copy":
                    shutil.copyfile(st["src"], base / st["path"])
                    out.append(None)
                elif o == "rm":
                    try:
                        (base / st["path"]).unlink()
                    except OSError:
                        pass
                    out.append(None)
                elif o == "attrs":
                    import ctypes
                    ctypes.windll.kernel32.SetFileAttributesW(str(base / st["path"]), st.get("n", 0x80))
                    out.append(None)
                elif o == "text":
                    try:
                        (base / st["path"]).write_bytes(st["text"].encode("utf-8"))
                    except OSError:
                        pass
                    out.append(None)
                else:
                    out.append(_step(o, st, g))
            res = {"ok": out}
        else:
            res = _step(op, req, g)
    finally:
        (urllib.request.urlopen, time.sleep, net.CACHE, sources._API_CACHE, sources.last_fallback,
         sources._CATALOG_CACHE, sources._NVIDIA_CACHE, prefs.FILE, du.time, watch.procs, log.write,
         log.exception) = saved
        prefs._good.clear()
        du._NEWEST = {}
        dlss.forget_walk()
    res["log"] = logged
    res["files"] = listing(d)
    res["calls"] = len(fake.calls)
    rec = (d / "g" / du.RECORD) if d is not None else None
    res["record"] = rec.read_bytes().decode("utf8", "replace") if rec is not None and rec.is_file() else None
    return res


# ------------------------------------------------------------------ fixtures

URL = "https://raw.githubusercontent.com/NVIDIA/DLSS/v310.9.1/lib/Windows_x86_64/rel/"
LBL = "310.9.1 (NVIDIA SDK)"


def _cat(size=0, extra=(), drop=(), url=True):
    out = {}
    for fam, name in (("dlss", "nvngx_dlss.dll"), ("dlssg", "nvngx_dlssg.dll"), ("dlssd", "nvngx_dlssd.dll")):
        if fam in drop:
            continue
        out[fam] = [{"tag": "v310.9.1", "label": LBL, "url": URL + name if url else "", "size": size,
                     "raw": name}] + [dict(x) for x in extra]
    return out


def requests(base: Path, games: list[Path]):
    lib = base / "lib"
    L = {
        "old": make_pe(lib / "old.dll", version=(310, 1, 0, 0)),
        "oldb": make_pe(lib / "oldb.dll", version=(310, 1, 0, 0), pad=64),
        "mid": make_pe(lib / "mid.dll", version=(310, 3, 0, 0)),
        "new": make_pe(lib / "new.dll", version=(310, 9, 1, 0), pad=210_000),
        "newsmall": make_pe(lib / "newsmall.dll", version=(310, 9, 1, 0)),
        "x32": make_pe(lib / "x32.dll", version=(310, 1, 0, 0), bits=32),
        "x32big": make_pe(lib / "x32big.dll", version=(310, 9, 1, 0), bits=32, pad=210_000),
        "nover": make_pe(lib / "nover.dll", version=None, pad=10),
        "nover_big": make_pe(lib / "nover_big.dll", version=None, pad=210_000),
        "future": make_pe(lib / "future.dll", version=(311, 0, 0, 0)),
    }
    (lib / "notpe.dll").write_bytes(b"MZ" + b"\0" * 250_000)
    L["notpe"] = lib / "notpe.dll"
    C = {k: str(v) for k, v in L.items()}
    n = 0

    def d():
        nonlocal n
        n += 1
        return str(base / f"r{n}")

    def cp(path, k, **kw):
        return {"path": path, "copy": C[k], **kw}

    def G(dd, exe="g/Bin/Game.exe", **kw):
        out = {"name": "Game \u00e9", "folder": dd + "/g", "bitness": 64}
        if exe:
            out["exe"] = dd + "/" + exe
        out.update(kw)
        return out

    def dl(k="new", fam="dlss", lbl=LBL):
        return cp(f"cache/{fam}-{lbl}.dll", k)

    std = [cp("g/Bin/nvngx_dlss.dll", "old"), cp("g/Engine/Plugins/DLSS/nvngx_dlssg.dll", "old"),
           cp("g/nvngx_dlssd.dll", "mid"), {"path": "g/Bin/Game.exe", "text": "x"}]
    extra_files = [cp("g/host64/nvngx_dlss.dll", "old"), cp("g/x86/nvngx_dlssd.dll", "x32"),
                   cp("g/NVNGX_DLSS.DLL.bak", "old"), cp("g/Other/nvngx_dlss.dll", "nover")]
    caches = [dl(), dl(fam="dlssg"), dl(fam="dlssd")]
    CAT = json.dumps(_cat())

    def rec(rows):
        return {"path": "g/" + du.RECORD, "text": json.dumps({"tool": "dlss5-autopilot", "files": rows})}

    def man(where, files, name="dlss5-autopilot.json", key="files"):
        return {"path": f"{where}/{name}", "text": json.dumps({key: files})}

    # ---- the plain read paths, many folder shapes
    shapes = {
        "std": std,
        "std+extra": std + extra_files,
        "empty": [{"path": "g/Bin/Game.exe", "text": "x"}],
        "root-only": [cp("g/nvngx_dlss.dll", "old")],
        "install-backup": std + [cp("g/Bin/nvngx_dlss.dll.dlss5-autopilot-backup", "old"),
                                 cp("g/Bin/nvngx_dlss.dll.dlss5-dlss-original", "oldb")],
        "install-legacy-backup": std + [cp("g/Bin/nvngx_dlss.dll.dlss5kur-yedek", "old")],
        "our-dlss5-file": std + [man("g/Bin", ["nvngx_dlss.dll", "dxgi.dll"])],
        "our-dlss5-legacy": std + [man("g/Bin", ["nvngx_dlssd.dll"], "dlss5-installer.json", "dosyalar"),
                                   cp("g/Bin/nvngx_dlssd.dll", "old")],
        "our-dlss5-bad": std + [{"path": "g/Bin/dlss5-autopilot.json", "text": "[1]"},
                                {"path": "g/dlss5-autopilot.json", "text": "{bad"},
                                {"path": "g/Engine/Plugins/DLSS/dlss5-autopilot.json", "text": '{"files": 5}'}],
        "orphan-backup": std + [cp("g/Bin/nvngx_dlss.dll.dlss5-dlss-original", "mid")],
        "orphan-same": std + [cp("g/Bin/nvngx_dlss.dll.dlss5-dlss-original", "old")],
        "orphan-samever": std + [cp("g/Bin/nvngx_dlss.dll.dlss5-dlss-original", "oldb")],
        "missing": [cp("g/Bin/nvngx_dlss.dll.dlss5-dlss-original", "old"), {"path": "g/Bin/Game.exe", "text": "x"},
                    rec([{"path": "Bin/nvngx_dlss.dll", "family": "dlss", "original": "310.1", "written": "310.9.1",
                          "label": LBL}])],
        "updated": [cp("g/Bin/nvngx_dlss.dll", "new"), cp("g/Bin/nvngx_dlss.dll.dlss5-dlss-original", "old"),
                    rec([{"path": "Bin/nvngx_dlss.dll", "family": "dlss", "original": "310.1",
                          "written": "310.9.1", "size": L["new"].stat().st_size, "label": LBL}])],
        "updated-wrongsize": [cp("g/Bin/nvngx_dlss.dll", "new"),
                              rec([{"path": "Bin/nvngx_dlss.dll", "family": "dlss", "original": "310.1",
                                    "written": "310.9.1", "size": 5, "label": LBL}])],
    }
    for sname, files in shapes.items():
        for exe in ("g/Bin/Game.exe", None):
            for fresh in (False, True):
                dd = d()
                yield {"op": "scan", "dir": dd, "game": G(dd, exe), "setup": files, "fresh": fresh}
            dd = d()
            yield {"op": "scan_newest", "dir": dd, "game": G(dd, exe), "setup": files, "catalog": CAT}
            dd = d()
            yield {"op": "settle", "dir": dd, "game": G(dd, exe), "setup": files}
        dd = d()
        yield {"op": "scan", "dir": dd, "game": G(dd), "setup": files, "prewalk": True}
        for bits in (32, None, "64", 64.0, True):
            dd = d()
            yield {"op": "scan", "dir": dd, "game": G(dd, bitness=bits), "setup": files}

    # ---- the record, every shape
    good = {"path": "Bin/nvngx_dlss.dll", "family": "dlss", "original": "310.1", "written": "310.9.1",
            "size": 10, "label": LBL, "at": 5, "sha256": "A" * 64}
    rows_shapes = [
        [good], [good, good], [dict(good, path="Bin\\nvngx_dlss.dll"), good],
        [dict(good, path="./Bin//nvngx_dlss.dll")], [dict(good, path="Bin/../Bin/nvngx_dlss.dll")],
        [dict(good, path="../outside/nvngx_dlss.dll")], [dict(good, path="C:/Windows/System32/nvngx_dlss.dll")],
        [dict(good, path="{G}/Bin/nvngx_dlss.dll")], [dict(good, path="{G}\\nvngx_dlssd.dll", family="dlssd")],
        [dict(good, path="Bin/nvngx_dlssg.dll")], [dict(good, family="dlssg")], [dict(good, family="xx")],
        [dict(good, family=5)], [dict(good, family=None)], [dict(good, path=5)], [dict(good, path=None)],
        [dict(good, family=["dlss"])], [dict(good, family={"a": 1})], [dict(good, path=5, family=[1])],
        [dict(good, size="12")], [dict(good, size="abc")], [dict(good, size=None)], [dict(good, size=True)],
        [dict(good, size=-5)], [dict(good, size=1.9)], [dict(good, size=[1])], [dict(good, size="1e3")],
        [dict(good, sha256="a" * 63)], [dict(good, sha256="g" * 64)], [dict(good, sha256=None)],
        [dict(good, sha256="0123456789ABCDEF" * 4)], [dict(good, original=5, label=None, written=3.5, at="x")],
        [dict(good, original="", label="", written="", at=0)], [5, None, "x", [good]],
        [dict(good, path="")], [dict(good, path="nvngx_dlss.dll\u0000")], [dict(good, path="\u00e9/nvngx_dlss.dll")],
        [{"path": "Bin/nvngx_dlss.dll", "family": "dlss"}],
    ]
    for rows in rows_shapes:
        for exe in ("g/Bin/Game.exe", "g/Game.exe"):
            dd = d()
            gp = (dd + "/g").replace("\\", "/")
            text = json.dumps({"files": rows}).replace("{G}", gp)
            yield {"op": "load_record", "dir": dd, "game": G(dd, exe),
                   "setup": std + [{"path": "g/" + du.RECORD, "text": text}, {"path": "g/Bin", "dir": True}]}
    for raw in ["", "[1]", "null", '{"files": 5}', '{"files": {"a": 1}}', "\ufeff{}", "{bad", "[" * 5000,
                '{"files": [' + "[" * 3000 + "]" * 3000 + "]}"]:
        dd = d()
        yield {"op": "load_record", "dir": dd, "game": G(dd), "setup": std + [{"path": "g/" + du.RECORD, "text": raw}]}
    for hx in ("fffe7b007d00", "7b2266696c6573223a205b7b2270617468223a2022ff227d5d7d"):
        dd = d()
        yield {"op": "load_record", "dir": dd, "game": G(dd), "setup": std + [{"path": "g/" + du.RECORD, "hex": hx}]}
    dd = d()
    yield {"op": "load_record", "dir": dd, "game": G(dd), "setup": std + [{"path": "g/" + du.RECORD, "dir": True}]}
    special = [dict(good, size="1e400"), dict(good, size=1e400), dict(good, at=float("inf")),
               dict(good, size=float("nan"))]
    for r in special:
        dd = d()
        yield {"op": "load_record", "dir": dd, "game": G(dd),
               "setup": std + [{"path": "g/" + du.RECORD, "text": json.dumps({"files": [r]})}]}

    # ---- update, every refusal and outcome
    ac = [{"path": "g/EasyAntiCheat/EasyAntiCheat_x64.dll", "text": "x"}]
    up_cases = [
        ("plain", std + caches, {}),
        ("plain-extra", std + extra_files + caches, {}),
        ("only-dlss", std + caches, {"families": json.dumps(["dlss"])}),
        ("fams-str", std + caches, {"families": json.dumps("dlssg")}),
        ("fams-none-match", std + caches, {"families": json.dumps(["xx"])}),
        ("fams-int", std + caches, {"families": json.dumps(5)}),
        ("no-cache", std, {}),
        ("one-cache", std + [dl()], {}),
        ("small", std + [dl("newsmall")], {"families": json.dumps(["dlss"])}),
        ("x32big", std + [dl("x32big")], {"families": json.dumps(["dlss"])}),
        ("notpe", std + [dl("notpe")], {"families": json.dumps(["dlss"])}),
        ("nover", std + [dl("nover_big")], {"families": json.dumps(["dlss"])}),
        ("size-mismatch", std + caches, {"catalog": json.dumps(_cat(size=123))}),
        ("size-match", std + caches, {"catalog": json.dumps(_cat(size=L["new"].stat().st_size))}),
        ("size-bad", std + caches, {"catalog": json.dumps(_cat(size="abc"))}),
        ("no-url", std + caches, {"catalog": json.dumps(_cat(url=False))}),
        ("drop-dlssg", std + caches, {"catalog": json.dumps(_cat(drop=("dlssg",)))}),
        ("offline-cat", std + caches, {"catalog": json.dumps({})}),
        ("list-cat", std + caches, {"catalog": json.dumps([1])}),
        ("junk-entries", std + caches, {"catalog": json.dumps({"dlss": [5, "x", {"label": "1"},
                                                                         {"url": "u", "label": None}],
                                                                "dlssg": "abc", "dlssd": None})}),
        ("older-cat", std + [dl(lbl="310.0.1 (NVIDIA SDK)")],
         {"catalog": json.dumps({"dlss": [{"label": "310.0.1 (NVIDIA SDK)", "url": URL + "x", "size": 0}]})}),
        ("multi", std + caches + [dl(lbl="310.5.0")],
         {"catalog": json.dumps(_cat(extra=[{"tag": "v310.5", "label": "310.5.0", "url": URL + "y"},
                                            {"tag": "v400", "label": "v400.1", "url": ""}]))}),
        ("build-label", std + [dl(lbl="310.5.0"), dl(fam="dlssg", lbl="310.5.0"), dl(fam="dlssd", lbl="310.5.0")],
         {"build": "310.5.0", "catalog": json.dumps(_cat(extra=[{"tag": "v310.5", "label": "310.5.0",
                                                                "url": URL + "y"}]))}),
        ("build-tag", std + [dl(lbl="310.5.0"), dl(fam="dlssg", lbl="310.5.0"), dl(fam="dlssd", lbl="310.5.0")],
         {"build": "v310.5", "catalog": json.dumps(_cat(extra=[{"tag": "v310.5", "label": "310.5.0",
                                                               "url": URL + "y"}]))}),
        ("build-tag-nolabel", std + caches, {"build": "v9", "catalog": json.dumps(_cat(extra=[{"tag": "v9",
                                                                                             "url": URL}]))}),
        ("build-missing", std + caches, {"build": "999", "catalog": CAT}),
        ("build-empty", std + caches, {"build": "", "catalog": CAT}),
        ("build-junk-pool", std + caches, {"build": "x", "catalog": json.dumps({**_cat(), "dlss": [5]})}),
        ("anticheat", std + caches + ac, {}),
        ("anticheat-allowed", std + caches + ac, {"allow_anticheat": True}),
        ("nothing", [{"path": "g/Bin/Game.exe", "text": "x"}] + caches, {}),
        ("current", [cp("g/Bin/nvngx_dlss.dll", "future"), {"path": "g/Bin/Game.exe", "text": "x"}] + caches, {}),
        ("install-layer", shapes["install-backup"] + caches, {}),
        ("missing", shapes["missing"] + caches, {}),
        ("updated", shapes["updated"] + caches, {}),
        ("updated-relabel", shapes["updated"] + caches, {"catalog": json.dumps(_cat(extra=()))}),
        ("orphan-backup", shapes["orphan-backup"] + caches, {}),
        ("orphan-same", shapes["orphan-same"] + caches, {}),
        ("orphan-samever", shapes["orphan-samever"] + caches, {}),
        ("ro-runtime", [cp("g/Bin/nvngx_dlss.dll", "old", attrs=1)] + caches, {}),
        ("ro-second", [cp("g/Bin/nvngx_dlss.dll", "old"), cp("g/nvngx_dlssd.dll", "old", attrs=1)] + caches, {}),
        ("hidden-backup-slot", std + caches + [{"path": "g/Bin/nvngx_dlss.dll.dlss5-dlss-part", "text": "x",
                                                "attrs": 2}], {}),
        ("hidden-bak-part", std + caches + [{"path": "g/Bin/nvngx_dlss.dll.dlss5-dlss-original.dlss5-dlss-part",
                                             "text": "x", "attrs": 2}], {}),
        ("ro-record", std + caches + [{"path": "g/" + du.RECORD, "text": "{}", "attrs": 1}], {}),
        ("record-dir", std + caches + [{"path": "g/" + du.RECORD + ".tmp", "dir": True}], {}),
        ("written-here", [cp("g/Bin/nvngx_dlss.dll", "mid"),
                          rec([{"path": "Bin/nvngx_dlss.dll", "family": "dlss", "original": "310.1",
                                "written": "310.3", "label": "x", "sha256": "{SHA_MID}"}])] + caches, {}),
        ("written-nohash", [cp("g/Bin/nvngx_dlss.dll", "mid"),
                            rec([{"path": "Bin/nvngx_dlss.dll", "family": "dlss", "original": "310.1",
                                  "written": "310.3", "label": "x"}])] + caches, {}),
        ("displaced-taken", shapes["orphan-backup"] + caches + [
            cp(f"g/Bin/nvngx_dlss.dll.dlss5-dlss-displaced-{int(CLOCK)}", "old")], {}),
    ]
    import hashlib
    sha_mid = hashlib.sha256(L["mid"].read_bytes()).hexdigest()
    for name, files, kw in up_cases:
        files = [dict(f, text=f["text"].replace("{SHA_MID}", sha_mid)) if "text" in f else f for f in files]
        dd = d()
        yield {"op": "update", "dir": dd, "game": G(dd), "setup": files, **{"catalog": CAT, **kw}}
    # running, and the network path to NVIDIA's list
    dd = d()
    yield {"op": "update", "dir": dd, "game": G(dd), "setup": std + caches,
           "procs": [[10, 4, "Game.exe", dd + "\\g\\Bin\\Game.exe"]]}
    dd = d()
    yield {"op": "update", "dir": dd, "game": G(dd, install_root=dd + "/g/Sub"), "setup": std + caches,
           "procs": [[10, 4, "Game.exe", dd + "\\g\\Sub\\Game.exe"]]}
    dd = d()
    yield {"op": "update", "dir": dd, "game": G(dd, bitness=32), "setup": std + caches}
    for table in ({"https://github.com/NVIDIA/DLSS/releases/latest": latest("NVIDIA/DLSS", "v310.9.1")}, {},
                  {"https://github.com/NVIDIA/DLSS/releases/latest": latest("NVIDIA/DLSS", "")}):
        dd = d()
        yield {"op": "update", "dir": dd, "game": G(dd), "setup": std + caches, "net": table}
        dd = d()
        yield {"op": "update", "dir": dd, "game": G(dd), "setup": std + caches, "net": table, "build": LBL}
        dd = d()
        yield {"op": "newest", "dir": dd, "game": G(dd), "net": table,
               "calls": [[None, False], [None, False], [None, True], [CAT, False], ["{}", False],
                         [json.dumps({"dlss": [{"url": "u", "label": "v2"}, {"url": "u", "label": "v10"},
                                               {"url": "u", "label": "v10", "x": 1}]}), False],
                         ["[1]", False], ["0", False], ["5", False], [None, False]]}

    # ---- restore, and whole sequences in one folder
    def seq(*steps):
        return list(steps)

    UP = {"do": "update", "catalog": CAT}
    RS = {"do": "restore"}
    SC = {"do": "scan"}
    ST = {"do": "settle"}
    LR = {"do": "load_record"}
    flows = [
        seq(UP, SC, RS, SC, LR),
        seq(UP, UP, RS),
        seq(UP, {"do": "copy", "path": "g/Bin/nvngx_dlss.dll", "src": C["old"]}, ST, SC, RS),
        seq(UP, {"do": "copy", "path": "g/Bin/nvngx_dlss.dll", "src": C["mid"]}, ST, SC, RS, SC),
        seq(UP, {"do": "copy", "path": "g/Bin/nvngx_dlss.dll", "src": C["future"]}, ST, UP, RS),
        seq(UP, {"do": "rm", "path": "g/Bin/nvngx_dlss.dll"}, ST, SC, UP, RS, SC),
        seq(UP, {"do": "rm", "path": "g/Bin/nvngx_dlss.dll.dlss5-dlss-original"}, ST, SC, UP, RS),
        seq(UP, {"do": "rm", "path": "g/Bin/nvngx_dlss.dll.dlss5-dlss-original"},
            {"do": "rm", "path": "g/Bin/nvngx_dlss.dll"}, ST, RS),
        seq(UP, {"do": "copy", "path": "g/Bin/nvngx_dlss.dll.dlss5-autopilot-backup", "src": C["new"]},
            SC, UP, RS, SC),
        seq(UP, {"do": "copy", "path": "g/Bin/nvngx_dlss.dll.dlss5-autopilot-backup", "src": C["mid"]},
            {"do": "copy", "path": "g/Bin/nvngx_dlss.dll", "src": C["future"]}, RS, SC),
        seq(UP, {"do": "rm", "path": "g/Bin/nvngx_dlss.dll.dlss5-dlss-original"},
            {"do": "copy", "path": "g/Bin/nvngx_dlss.dll.dlss5-autopilot-backup", "src": C["new"]}, RS),
        seq(UP, {"do": "attrs", "path": "g/Bin/nvngx_dlss.dll", "n": 1}, RS, SC),
        seq(UP, {"do": "attrs", "path": "g/" + du.RECORD, "n": 1}, RS, LR),
        seq(UP, {"do": "text", "path": "g/" + du.RECORD, "text": "{broken"}, SC, RS, SC),
        seq(UP, {"do": "rm", "path": "g/" + du.RECORD}, SC, UP, RS, SC),
        seq(dict(UP, families=json.dumps(["dlssg"])), dict(RS, families=json.dumps(["dlss"])), RS),
        seq(RS, ST, SC),
        seq({"do": "copy", "path": "g/Bin/nvngx_dlss.dll.dlss5-dlss-original", "src": C["oldb"]}, RS, SC),
        seq({"do": "copy", "path": "g/Bin/nvngx_dlss.dll.dlss5-dlss-original", "src": C["mid"]},
            {"do": "copy", "path": f"g/Bin/nvngx_dlss.dll.dlss5-dlss-displaced-{int(CLOCK)}", "src": C["old"]},
            RS, SC),
        seq(UP, {"do": "copy", "path": "g/Bin/nvngx_dlss.dll", "src": C["oldb"]}, ST, RS),
    ]
    for i, steps in enumerate(flows):
        for setup_ in (std + caches, std + extra_files + caches):
            dd = d()
            yield {"op": "seq", "dir": dd, "game": G(dd), "setup": setup_, "steps": steps}
    for name, files, kw in up_cases[:12] + up_cases[33:]:
        files = [dict(f, text=f["text"].replace("{SHA_MID}", sha_mid)) if "text" in f else f for f in files]
        dd = d()
        yield {"op": "restore", "dir": dd, "game": G(dd), "setup": files}
    dd = d()
    yield {"op": "restore", "dir": dd, "game": G(dd), "setup": shapes["updated"],
           "procs": [[10, 4, "Game.exe", dd + "\\g\\Bin\\Game.exe"]]}

    # ---- the hold list, the guards' words, the text helpers, the page's cache
    holds = [None, [], ["{F}"], ["{F}".upper()], "{F}", 5, {"{F}": 1}, [5, None, "{F}/"], "abc"]
    for h in holds:
        dd = d()
        f = dd + "/g"
        st = [] if h is None else [{"path": "settings.json",
                                     "text": json.dumps({"dlss_hold": json.loads(json.dumps(h).replace("{F}", f.replace("\\", "/")))})}]
        yield {"op": "held", "dir": dd, "setup": st,
               "steps": [{"do": "held", "game": G(dd)}, {"do": "set", "on": True, "game": G(dd)},
                         {"do": "held", "game": G(dd)}, {"do": "set", "on": True, "game": G(dd)},
                         {"do": "set", "on": False, "game": G(dd)}, {"do": "held", "game": G(dd)},
                         {"do": "held", "game": {"folder": f.upper(), "name": "x"}}]}
    for files in (std, std + ac, [{"path": "g/BattlEye/BEService_x64.exe", "text": "x"}]):
        dd = d()
        yield {"op": "info", "dir": dd, "game": G(dd), "setup": files, "folder": dd + "/g"}
    for folder in ("{d}/nope", "{d}/g/file.txt", "C:\\XboxGames\\X\\Content", "{d}/g"):
        dd = d()
        yield {"op": "info", "dir": dd, "game": G(dd), "setup": [{"path": "g/file.txt", "text": "x"}],
               "folder": folder.replace("{d}", dd)}
    for v in ["310.9.1 (NVIDIA SDK)", "v310.9", "  v1.2.3x", "x1", "", "\u0663.\u0661", "v", "1..2", "\t1.2"]:
        yield {"op": "text", "v": v, "folder": str(base)}
    for v, f in (("a/b/../c", str(base)), ("//a//b", str(base)), ("///a/./b/", str(base)), ("../../x", str(base)),
                 (str(base / "lib" / "old.dll"), str(base)), (str(base / "lib" / "old.dll"), str(base / "LIB")),
                 (str(base / "lib"), "C:\\elsewhere"), ("rel\\x.dll", "rel"), ("/..", str(base))):
        yield {"op": "text", "v": v, "folder": f}
    caches_ = [None, "{}", '{"games": {}}', '{"games": {"a": 1}, "x": [1]}', '{"games": []}', "[1]", "{bad",
               "\ufeff{}"]
    for c in caches_:
        for save in (None, '{"games": {"k": {"v": 1}}, "t": 1.5}', "[1]"):
            dd = d()
            st = [] if c is None else [{"path": du.CACHE_NAME, "text": c}]
            yield {"op": "cache", "dir": dd, "setup": st, "save": save}
    dd = d()
    yield {"op": "cache", "dir": dd, "setup": [{"path": du.CACHE_NAME, "dir": True}], "save": "{}"}

    # ---- this machine's games: scan read only (no writes, no record)
    for gd in games:
        for bits in (64, 32):
            yield {"op": "scan", "game": {"name": gd.name, "folder": str(gd), "bitness": bits}}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
# The twin is core/'s own source with each fix applied as a text edit (so
# nothing else of the function can drift), exec'd into a copy of the
# module's namespace for the length of one question.
import contextlib  # noqa: E402
import inspect  # noqa: E402
import textwrap  # noqa: E402

_EDITS = {
    "load_record": [
        ("if not isinstance(rel, str) or fam not in FILE_OF:",
         "if not isinstance(rel, str) or not isinstance(fam, str) or fam not in FILE_OF:"),
        ("except (TypeError, ValueError):\n            size = 0",
         "except (TypeError, ValueError, OverflowError):\n            size = 0"),
    ],
    "_replace_one": [
        ('want = int(build.get("size") or 0)',
         'try:\n        want = int(build.get("size") or 0)\n'
         '    except (TypeError, ValueError, OverflowError):\n        want = 0'),
    ],
    "update": [
        ("pool = (catalog if catalog is not None else sources.nvidia_dlss()).get(e.family) or []",
         "pool = (catalog if catalog is not None else sources.nvidia_dlss()).get(e.family) or []\n"
         "            pool = [x for x in pool if isinstance(x, dict) and \"label\" in x] "
         "if isinstance(pool, list) else []"),
    ],
    "set_held": [
        ('cur = [x for x in (prefs.get("dlss_hold") or [])',
         'cur = [x for x in (lambda v: v if isinstance(v, list) else [])(prefs.get("dlss_hold"))'),
    ],
}


class _Json:
    """json for the twin: a RecursionError out of loads is a ValueError,
    i.e. an unreadable file (dlssupdate-record)."""

    def __getattr__(self, k):
        return getattr(json, k)

    @staticmethod
    def loads(*a, **kw):
        try:
            return json.loads(*a, **kw)
        except RecursionError:
            raise ValueError("nested too deep")


def _patched():
    out = {}
    for name, edits in _EDITS.items():
        src = textwrap.dedent(inspect.getsource(getattr(du, name)))
        for a, b in edits:
            assert src.count(a) == 1, (name, a)
            src = src.replace(a, b)
        ns = {}
        exec(compile(src, f"<twin {name}>", "exec"), du.__dict__, ns)
        out[name] = ns[name]
    return out


_TWIN = None


@contextlib.contextmanager
def _twin():
    global _TWIN
    if _TWIN is None:
        _TWIN = _patched()
    old = {k: getattr(du, k) for k in _TWIN}
    old_json = du.json
    for k, f in _TWIN.items():
        setattr(du, k, f)
    du.json = _Json()
    try:
        yield
    finally:
        for k, f in old.items():
            setattr(du, k, f)
        du.json = old_json


def _fid(req):
    t = json.dumps(req)
    if "dlss_hold" in t:
        return "dlssupdate-held"
    if '"build"' in t or "catalog" in t:
        return "dlssupdate-catalog"
    return "dlssupdate-record"


def py_fixed(req):
    with _twin():
        ans = py_answer(req)
    return {"id": _fid(req), "ans": ans}


def FIXED(base):
    """Proofs on load_record: core/ raised (the error is the whole answer's
    "err"), the port answers the safe rows; the log, the folder and the
    record text beside it stay core/'s own."""
    out = []
    good = {"path": "Bin/nvngx_dlss.dll", "family": "dlss", "size": 10}
    for i, (rows, err) in enumerate((([dict(good, family=["dlss"])], "TypeError"),
                                     ([dict(good, family={"a": 1})], "TypeError"),
                                     ([dict(good, size=1e400)], "OverflowError"))):
        dd = str(base / f"fix{i}")
        req = {"op": "load_record", "dir": dd, "game": {"name": "G", "folder": dd + "/g", "bitness": 64},
               "setup": [{"path": "g/" + du.RECORD, "text": json.dumps({"files": rows})}]}
        py = py_answer(req)
        assert py.get("err") == err, py
        rs = {k: v for k, v in py.items() if k != "err"}
        if i < 2:
            rs = {"ok": "[]", **rs}
        else:
            row = {"path": "Bin/nvngx_dlss.dll", "family": "dlss", "original": "", "written": "", "size": 0,
                   "label": "", "at": 0, "sha256": ""}
            rs = {"ok": json.dumps([row]), **rs}
        out.append({"id": "dlssupdate-record", "req": req, "py": py, "rs": rs})
    dd = str(base / "fixdeep")
    req = {"op": "load_record", "dir": dd, "game": {"name": "G", "folder": dd + "/g", "bitness": 64},
           "setup": [{"path": "g/" + du.RECORD, "text": "[" * 5000}]}
    py = py_answer(req)
    if py.get("err") == "RecursionError":
        out.append({"id": "dlssupdate-record", "req": req, "py": py,
                    "rs": {"ok": "[]", **{k: v for k, v in py.items() if k != "err"}}})
    return out
