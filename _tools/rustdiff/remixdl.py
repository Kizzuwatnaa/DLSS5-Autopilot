r"""core/remixdl.py against the port: urlparse/repo_of over hostile URLs,
remix_root and inspect over archive layouts (GTA IV's wrapped folder,
NFSU2's root, a bare proxy, doubled .trex), resolve over recorded and
hostile release lists, install into game folders on the fake network
(backups, a mod already there, traversal, a full record of a half-done
copy, progress), installed() over every record shape, and remove() over
hostile records - all inside each question's own scratch folder.
"""
from __future__ import annotations

import io
import json
import zipfile
from pathlib import Path

from core import remixdl

from .net import E, _ok, _x, run

GH = "https://github.com"
MOD = "https://github.com/Author/Some-Remix-Mod"
API = "https://api.github.com/repos/Author/Some-Remix-Mod/releases?per_page=10"


def py_answer(req: dict):
    lines: list = []
    prog: list = []

    def go():
        op = req["op"]
        d = Path(req["dir"]) if req.get("dir") else Path(".")
        g = d / req["game"] if req.get("game") else d
        if op == "consts":
            return [remixdl.RECORD, remixdl.BACKUP_SUFFIX, sorted(remixdl._RUNTIME, key=["d3d9.dll", "dinput8.dll", "ddraw.dll"].index),
                    sorted(remixdl._CONF, key=["rtx.conf", "dxvk.conf"].index)]
        if op == "urlparse":
            from urllib.parse import urlparse
            p = urlparse(req.get("url", ""))
            return [p.scheme, p.netloc, p.path]
        if op == "repo_of":
            return remixdl.repo_of(req.get("url", ""))
        if op == "remix_root":
            return remixdl.remix_root(req.get("names") or [])
        if op == "inspect":
            r, lands = remixdl.inspect(d / req["zip"])
            return [r, lands]
        if op == "resolve":
            f = remixdl.resolve(req.get("url", ""))
            return {"tag": f.tag, "name": f.name, "url": f.url, "size": f.size, "root": f.root, "lands": f.lands}
        if op == "install":
            return remixdl.install(req.get("url", ""), g, log=lines.append,
                                   progress=(lambda a, b: prog.append([a, b])) if req.get("progress") else None)
        if op == "installed":
            return remixdl.installed(g)
        if op == "remove":
            return remixdl.remove(g, log=lines.append)
        if op == "human":
            from core import net
            v = req.get("v")
            return net.human(v or 0)
        raise AssertionError(op)

    out = run(req, go)
    out["cb"] = lines
    out["progress"] = prog
    return out


def zip_bytes(files: dict) -> bytes:
    b = io.BytesIO()
    with zipfile.ZipFile(b, "w") as z:
        for n, data in files.items():
            if n.endswith("/"):
                z.writestr(n, b"")
            else:
                z.writestr(n, data if isinstance(data, bytes) else data.encode())
    return b.getvalue()


GTA = {"GTAIV-Remix-CompatibilityMod/": b"", "GTAIV-Remix-CompatibilityMod/.trex/": b"",
       "GTAIV-Remix-CompatibilityMod/.trex/d3d9.dll": b"MZ remix", "GTAIV-Remix-CompatibilityMod/.trex/NvRemixBridge.exe": b"MZ",
       "GTAIV-Remix-CompatibilityMod/d3d9.dll": b"MZ bridge", "GTAIV-Remix-CompatibilityMod/dinput8.dll": b"MZ",
       "GTAIV-Remix-CompatibilityMod/dxvk.conf": b"d3d9.x=1", "GTAIV-Remix-CompatibilityMod/plugins/GTAIV.Remix.asi": b"MZ",
       "GTAIV-Remix-CompatibilityMod/launch.bat": b"@echo", "README.md": b"outside the root"}
NFSU2 = {".trex/d3d9.dll": b"MZ", "d3d9.dll": b"MZ", "rtx.conf": b"rtx.a=1", "rtx-remix/mods/x/mod.usda": b"#usda"}
PROXY = {"d3d9.dll": b"MZ", "INSTALL.txt": b"download the runtime"}
DOUBLE = {"A/.trex/d3d9.dll": b"MZ", "A/B/.trex/d3d9.dll": b"MZ", "A/x.txt": b"x", "A/B/y.txt": b"y"}
UPPER = {"Mod/.TREX/D3D9.DLL": b"MZ", "Mod/RTX.CONF": b"x"}
TIE = {"AB/.trex/d3d9.dll": b"MZ", "XY/q.txt": b"q"}
NOSLASH = {"x.trex/d3d9.dll": b"MZ", "x.trex/other": b"o"}
EVIL = {".trex/d3d9.dll": b"MZ", "ok.txt": b"fine", "../escape.txt": b"bad"}
EVIL2 = {".trex/d3d9.dll": b"MZ", "C:/abs.txt": b"bad"}
UNI = {"M\u00f6d/.trex/d3d9.dll": b"MZ", "M\u00f6d/\u015fey.conf": b"x"}
MANY = {".trex/d3d9.dll": b"MZ", **{f"rtx-remix/f{i:03}.dds": b"DDS" for i in range(60)}}
LAYOUTS = {"gta": GTA, "nfsu2": NFSU2, "proxy": PROXY, "double": DOUBLE, "upper": UPPER, "tie": TIE,
           "noslash": NOSLASH, "evil": EVIL, "evil2": EVIL2, "uni": UNI, "many": MANY, "empty": {}}


def rel(tag, names, sizes=None):
    return {"tag_name": tag, "assets": [{"name": n, "browser_download_url": f"{GH}/Author/Some-Remix-Mod/releases/download/{tag}/{n}",
                                         "size": (sizes or {}).get(n, 1000 + i)} for i, n in enumerate(names)]}


def J(v):
    return _ok(json.dumps(v))


def requests(base: Path, games: list[Path]):
    n = 0

    def d():
        nonlocal n
        n += 1
        return str(base / f"r{n}")

    yield {"op": "consts"}
    urls = ["https://github.com/a/b", "https://github.com/a", "https://github.com/", "https://github.com",
            "HTTPS://GitHub.com/A/B", "https://www.github.com/a/b/releases/tag/v1", "http://github.com/a/b",
            "github.com/a/b", "//github.com/a/b", "https://notgithub.com.evil/a/b", "https://x/github.com/a/b",
            "https://github.com:443/a/b", "https://user:pw@github.com/a/b", "https://github.com/a/b?x=1#y",
            "https://github.com//a//b//", "  https://github.com/a/b", "\x01\x1fhttps://github.com/a/b",
            "https://git\thub.com/a/b", "https://git\nhub.com/a/b", "https://\uff47ithub.com/a/b",
            "https://github.com\uff0fa/b", "https://gith\u2100ub.com/a/b", "https://github.com/a;b/c",
            "https://github.com/a/b;c", "ftp://github.com/a/b;p", "foo://github.com/a;b/c", "mailto:github.com",
            "https://[::1]/a/b", "https://[1.2.3.4]/a/b", "https://[v1.x]/a/b", "https://[vz]/a", "https://[v1.]/a",
            "https://[::1", "https://a]b/c", "https://[::1%eth0]/a/b", "https://[::1%]/a", "https://[::1%a%b]/",
            "https://x@[::1]:80/a/b", "https://[::1]x/a", "https://a[::1]/a", "https://[::ffff:1.2.3.4]/a/b",
            "https://[gggg::1]/", "https://[01.2.3.4]/", "https://[::1]]/", ":", "", "1https://github.com/a/b",
            "a+b.c-d://github.com/x/y", "https:github.com/a/b", "https:////github.com/a/b", "https://github.com/a/b/",
            "https://github.com/\u00f6/\u00fc", "https://GITHUB.COM/a/b", "https://github.com#/a/b",
            "https://github.com?/a/b", "\u00e9://github.com/a/b", "https://[v1a.b\n]/"]
    for u in urls:
        yield {"op": "urlparse", "url": u}
        yield {"op": "repo_of", "url": u}
    for names in [[], [".trex/d3d9.dll"], ["a/.trex/d3d9.dll"], ["A/.TREX/D3D9.DLL"], ["x.trex/d3d9.dll"],
                  ["a/b/.trex/d3d9.dll", "a/.trex/d3d9.dll", "cc/.trex/d3d9.dll"], ["/.trex/d3d9.dll"],
                  ["a/.trex/b/c.trex/d3d9.dll"], ["d3d9.dll", "rtx.conf"], [".trex/d3d9.dll.bak"],
                  ["\u00d6/.trex/d3d9.dll"], ["\u0130/.trex/d3d9.dll"], ["a/.trex/d3d9.dll", "a/.trex/d3d9.dll"],
                  ["abcd/.trex/d3d9.dll", "x/y/.trex/d3d9.dll"], ["abc/.trex/d3d9.dll", "x/y/z/.trex/d3d9.dll"]]:
        yield {"op": "remix_root", "names": names}
    for name, files in LAYOUTS.items():
        yield {"op": "inspect", "dir": d(), "zip": "m.zip", "setup": [{"path": "m.zip", "hex": zip_bytes(files).hex()}]}
    yield {"op": "inspect", "dir": d(), "zip": "m.zip", "setup": [{"path": "m.zip", "text": "not a zip"}]}
    yield {"op": "inspect", "dir": d(), "zip": "missing.zip"}
    for v in [0, 1, 1023, 1024, 1536, 5 * 1024 ** 2, 5e9, 3 * 1024 ** 4, -5, 1.5, True, "12", [1], {"a": 1}, None]:
        yield {"op": "human", "v": v}
    yield from resolve_requests(d)
    yield from install_requests(d)
    yield from record_requests(d)
    yield from game_requests(d, games)


def resolve_requests(d):
    shapes = [
        [rel("v2", ["Mod-v2.zip", "tools.zip"]), rel("v1", ["Mod-v1.zip"])],
        [rel("v2", ["notes.txt", "Mod.7z"]), rel("v1", ["Mod-v1.ZIP"])],
        [rel("v1", [])], [], {}, rel("v3", ["one.zip"]), "abc", 5, None, [5], ["x"], [{"assets": None}],
        [{"assets": "a.zip"}], [{"assets": {"a.zip": 1}}], [{"assets": [{"name": 5}]}],
        [{"assets": [{"name": "a.zip"}]}], [{"assets": [{"name": "a.zip", "browser_download_url": "u"}]}],
        [{"tag_name": 7, "assets": [{"name": "a.zip", "browser_download_url": 9, "size": "big"}]}],
        [{"assets": [{"name": None}]}], [{"assets": [{}]}], [{"assets": [[1]]}], [{"assets": [None]}],
        [{"tag_name": "t", "assets": [{"name": "A.Zip", "browser_download_url": "u", "size": 0}]}],
    ]
    for body in shapes:
        yield {"op": "resolve", "dir": d(), "url": MOD, "net": {API: J(body)}}
    yield {"op": "resolve", "dir": d(), "url": MOD, "net": {API: _x(E("HTTPError", "Not Found", code=404))}}
    yield {"op": "resolve", "dir": d(), "url": MOD, "net": {API: _ok(body="not json")}}
    for u in ["https://www.moddb.com/mods/x", "https://github.com/a", "", "https://[::1"]:
        yield {"op": "resolve", "dir": d(), "url": u}


def install_requests(d):
    games = {
        "fresh": [{"path": "g", "dir": True}],
        "existing": [{"path": "g/d3d9.dll", "text": "the game's own"}, {"path": "g/dxvk.conf", "text": "mine"},
                     {"path": "g/rtx.conf", "text": "old"}, {"path": "g/rtx.conf.dlss5-autopilot-backup", "text": "older"}],
        "remix_there": [{"path": "g/.trex/d3d9.dll", "text": "MZ"}],
        "ro_target": [{"path": "g/rtx.conf", "text": "ro", "attrs": 1}],
        "hidden_bak": [{"path": "g/rtx.conf", "text": "x"}, {"path": "g/rtx.conf.dlss5-autopilot-backup", "dir": True}],
        "hidden_record": [{"path": "g/dlss5-remix-mod.json", "text": "{}", "attrs": 2}],
        "dir_target": [{"path": "g/rtx.conf", "dir": True}],
        "file_as_dir": [{"path": "g/rtx-remix", "text": "a file"}],
    }
    for lname, files in LAYOUTS.items():
        zname = f"{lname}.zip"
        url = f"{GH}/Author/Some-Remix-Mod/releases/download/v1/{zname}"
        net = {API: J([rel("v1", [zname])]), url: _ok(hx=zip_bytes(files).hex())}
        for gname, gfiles in games.items():
            if lname not in ("nfsu2", "gta") and gname != "fresh":
                continue
            for progress in [False, True]:
                yield {"op": "install", "dir": d(), "url": MOD, "game": "g", "setup": gfiles, "net": net,
                       "progress": progress}
    url = f"{GH}/Author/Some-Remix-Mod/releases/download/v1/nfsu2.zip"
    for size in ["12", [1], 5e9, True, 0, None]:
        body = [{"tag_name": "v1", "assets": [{"name": "nfsu2.zip", "browser_download_url": url, "size": size}]}]
        yield {"op": "install", "dir": d(), "url": MOD, "game": "g", "setup": games["fresh"],
               "net": {API: J(body), url: _ok(hx=zip_bytes(NFSU2).hex())}}
    yield {"op": "install", "dir": d(), "url": MOD, "game": "g", "setup": games["fresh"],
           "net": {API: J([rel("v1", ["nfsu2.zip"])]), url: _x(E("HTTPError", "Not Found", code=404))}}
    yield {"op": "install", "dir": d(), "url": MOD, "game": "g", "setup": games["fresh"],
           "net": {API: J([rel("v1", ["nfsu2.zip"])]), url: _ok(body="<html>")}}
    yield {"op": "install", "dir": d(), "url": "https://www.moddb.com/x", "game": "g", "setup": games["fresh"]}
    yield {"op": "install", "dir": d(), "url": MOD, "game": "missing", "net": {API: J([])}}


GOOD = {"mod_url": MOD, "tag": "v1", "asset": "m.zip", "files": [".trex/d3d9.dll", "rtx.conf", "sub/deep/x.dds", "d3d9.dll"],
        "backups": ["d3d9.dll.dlss5-autopilot-backup"], "complete": True}
LAYOUT = [{"path": "g/.trex/d3d9.dll", "text": "MZ"}, {"path": "g/rtx.conf", "text": "r"},
          {"path": "g/sub/deep/x.dds", "text": "dds"}, {"path": "g/d3d9.dll", "text": "mod's"},
          {"path": "g/d3d9.dll.dlss5-autopilot-backup", "text": "game's own"}, {"path": "g/sub/keep.txt", "text": "k"}]


def record_requests(d):
    recs = [GOOD, {}, [], "x", 5, None, {"files": None, "backups": None}, {"files": "ab", "backups": "cd"},
            {"files": 5}, {"backups": 5}, {"files": [5]}, {"files": [None]}, {"files": [[1]]}, {"files": [{"a": 1}]},
            {"backups": [5]}, {"backups": ["short"]}, {"backups": ["..dlss5-autopilot-backup"]},
            {"backups": [".dlss5-autopilot-backup"]}, {"backups": [""]}, {"backups": {"d3d9.dll.dlss5-autopilot-backup": 1}},
            {"files": {"rtx.conf": 1, "sub/deep/x.dds": 2}}, {"files": ["../outside.txt", "missing.dll", "", "."]},
            {"files": ["rtx.conf", "RTX.CONF", "sub/deep/x.dds"], "backups": ["rtx.conf.dlss5-autopilot-backup"]},
            {"files": ["d3d9.dll"], "backups": ["d3d9.dll.dlss5-autopilot-backup", "d3d9.dll.dlss5-autopilot-backup"]},
            {"files": ["sub"], "backups": []}, {"files": [True]}, {"files": [1.5]}]
    for r in recs:
        for layout in [LAYOUT, LAYOUT + [{"path": "outside.txt", "text": "o"}]]:
            files = layout + [{"path": "g/dlss5-remix-mod.json", "text": json.dumps(r)}]
            yield {"op": "installed", "dir": d(), "game": "g", "setup": files}
            yield {"op": "remove", "dir": d(), "game": "g", "setup": files}
    # files the record names that cannot be removed or restored
    ro = [{"path": "g/rtx.conf", "text": "r", "attrs": 1}, {"path": "g/d3d9.dll", "text": "m", "attrs": 1},
          {"path": "g/d3d9.dll.dlss5-autopilot-backup", "text": "own"},
          {"path": "g/dlss5-remix-mod.json", "text": json.dumps(GOOD)}]
    yield {"op": "remove", "dir": d(), "game": "g", "setup": ro}
    ro2 = [{"path": "g/d3d9.dll.dlss5-autopilot-backup", "text": "own", "attrs": 1},
           {"path": "g/dlss5-remix-mod.json", "text": json.dumps(GOOD), "attrs": 1}]
    yield {"op": "remove", "dir": d(), "game": "g", "setup": ro2}
    for text in ["", "{bad", "\ufeff{}", "[1]", "null", '{"a": 1}', "[" * 50 + "]" * 50, "[" * 1500 + "]" * 1500, "{\"a\": " * 1200 + "1" + "}" * 1200, "[" * 5000 + "]" * 5000,
                 '{"files": ["a"], "files": ["b"]}']:
        yield {"op": "installed", "dir": d(), "game": "g", "setup": [{"path": "g/dlss5-remix-mod.json", "text": text}]}
        yield {"op": "remove", "dir": d(), "game": "g", "setup": [{"path": "g/dlss5-remix-mod.json", "text": text}, {"path": "g/a", "text": "a"}]}
    for hx in ["fffe7b007d00", "c3", "7b2266696c6573223a205b22c3a9225d7d"]:
        yield {"op": "installed", "dir": d(), "game": "g", "setup": [{"path": "g/dlss5-remix-mod.json", "hex": hx}]}
    yield {"op": "installed", "dir": d(), "game": "g", "setup": [{"path": "g/dlss5-remix-mod.json", "dir": True}]}
    yield {"op": "installed", "dir": d(), "game": "nope"}
    yield {"op": "remove", "dir": d(), "game": "nope"}


def game_requests(d, games):
    # read only: the record lookup on every game folder here
    for g in games:
        yield {"op": "installed", "dir": d(), "game": str(g)}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
#   remixdl-remove    every record entry checked before it is touched: a
#                     string, inside the game folder once resolved, a backup
#                     entry "<name>.dlss5-autopilot-backup"; lists only
#   remixdl-installed a record that is not UTF-8 or nests too deep is none
#   remixdl-root      equal-length roots: the first in the archive wins
import contextlib  # noqa: E402
import json as _json  # noqa: E402

from core import net as _net  # noqa: E402

_ORIG = (remixdl.installed, remixdl.remove, remixdl.remix_root)


def _installed_fixed(game_dir):
    try:
        data = _json.loads((Path(game_dir) / remixdl.RECORD).read_text(encoding="utf8"))
        return data if isinstance(data, dict) else None
    except (OSError, ValueError, RecursionError):
        return None


def _within(game_dir, rel):
    try:
        _net.inside(game_dir, rel, absolute_ok=True)
        return True
    except Exception:
        return False


def _remove_fixed(game_dir, log=None):
    log = log or (lambda *_: None)
    game_dir = Path(game_dir)
    rec = remixdl.installed(game_dir)
    if not rec:
        raise remixdl.NotAModError("No record of a Remix mod installed by this tool in "
                                   "this folder, so there is nothing safe to remove.")
    S = remixdl.BACKUP_SUFFIX

    def listed(k):
        v = rec.get(k)
        return v if isinstance(v, list) else []
    gone, restored = [], set()
    for rel in listed("backups"):
        if not isinstance(rel, str):
            continue
        bak = game_dir / rel
        oname = bak.name[:-len(S)]
        if not rel.endswith(S) or oname in ("", ".", ".."):
            log(f"      skipped {rel}: not a backup this tool writes")
            continue
        if not _within(game_dir, rel):
            log(f"      skipped {rel}: it is not inside the game folder")
            continue
        restored.add(rel[:-len(S)])
        orig = bak.with_name(oname)
        try:
            if bak.is_file():
                orig.write_bytes(bak.read_bytes())
                bak.unlink()
                gone.append(rel)
        except OSError as e:
            log(f"      could not restore {orig.name}: {e}")
    files = []
    for rel in listed("files"):
        if not isinstance(rel, str) or rel in restored:
            continue
        if not _within(game_dir, rel):
            log(f"      skipped {rel}: it is not inside the game folder")
            continue
        files.append(rel)
        p = game_dir / rel
        try:
            if p.is_file():
                p.unlink()
                gone.append(rel)
        except OSError as e:
            log(f"      could not remove {rel}: {e}")
    for rel in sorted(sorted({str(Path(r).parent) for r in files}), key=len, reverse=True):
        if rel in (".", ""):
            continue
        try:
            (game_dir / rel).rmdir()
        except OSError:
            pass
    try:
        (game_dir / remixdl.RECORD).unlink()
    except OSError:
        pass
    log(f"      removed {len(gone)} files")
    return gone


def _root_fixed(names):
    trex = [n for n in names if n.lower().endswith(".trex/d3d9.dll")]
    if not trex:
        return None
    roots = list(dict.fromkeys(n[:-len("/.trex/d3d9.dll")] if "/.trex/" in n.lower() else ""
                               for n in trex))
    return sorted(roots, key=len)[0]


@contextlib.contextmanager
def _twin():
    remixdl.installed, remixdl.remove, remixdl.remix_root = _installed_fixed, _remove_fixed, _root_fixed
    try:
        yield
    finally:
        remixdl.installed, remixdl.remove, remixdl.remix_root = _ORIG


_IDS = {"installed": "remixdl-installed", "remove": "remixdl-remove", "remix_root": "remixdl-root",
        "inspect": "remixdl-root", "resolve": "remixdl-root", "install": "remixdl-root"}


def py_fixed(req):
    fid = _IDS.get(req.get("op"))
    if fid is None:
        return None
    if req.get("dir"):
        _clear(Path(req["dir"]))      # a read-only fixture the last run left
    with _twin():
        ans = py_answer(req)
    return {"id": fid, "ans": ans}


def _clear(d):
    import os
    import shutil
    import stat

    def again(func, path, _exc):
        try:
            os.chmod(path, stat.S_IWRITE)
            func(path)
        except OSError:
            pass
    if d.exists():
        shutil.rmtree(d, onexc=again)


def FIXED(base):
    rec = lambda files, backups: {"path": "g/dlss5-remix-mod.json",  # noqa: E731
                                  "text": _json.dumps({"files": files, "backups": backups})}
    out = []
    n = [0]

    def d():
        n[0] += 1
        return str(base / "fix" / f"{n[0]:03d}")
    # "../outside.txt" in files: core/ deletes a file beside the game folder
    req = {"op": "remove", "dir": d(), "game": "g",
           "setup": [rec(["a.dll", "../outside.txt"], []), {"path": "g/a.dll", "text": "a"},
                     {"path": "outside.txt", "text": "keep me"}]}
    a, tw = py_answer(req), py_fixed(req)["ans"]
    assert "outside.txt" not in str(a.get("files")) and "outside.txt" in str(tw.get("files")), (a, tw)
    out.append({"id": "remixdl-remove", "req": req, "py": a, "rs": tw})
    # a backup entry restores over a path outside the game folder
    req = {"op": "remove", "dir": d(), "game": "g",
           "setup": [rec([], ["../victim.txt" + remixdl.BACKUP_SUFFIX]),
                     {"path": "victim.txt" + remixdl.BACKUP_SUFFIX, "text": "evil"},
                     {"path": "victim.txt", "text": "mine"}]}
    a, tw = py_answer(req), py_fixed(req)["ans"]
    out.append({"id": "remixdl-remove", "req": req, "py": a, "rs": tw})
    # a short backup entry: core/ raises after the files before it are gone
    req = {"op": "remove", "dir": d(), "game": "g",
           "setup": [rec(["a.dll"], ["x", remixdl.BACKUP_SUFFIX]), {"path": "g/a.dll", "text": "a"}]}
    a, tw = py_answer(req), py_fixed(req)["ans"]
    assert a.get("err") == "ValueError" and tw.get("ok") == ["a.dll"], (a, tw)
    out.append({"id": "remixdl-remove", "req": req, "py": a, "rs": tw})
    # a record that is not UTF-8
    req = {"op": "installed", "dir": d(), "game": "g",
           "setup": [{"path": "g/dlss5-remix-mod.json", "hex": "7b2266223a22ff227d"}]}
    a, tw = py_answer(req), py_fixed(req)["ans"]
    assert a.get("err") == "UnicodeDecodeError" and tw.get("ok") is None, (a, tw)
    out.append({"id": "remixdl-installed", "req": req, "py": a, "rs": tw})
    return out


_requests_core = requests


def requests(base, games):
    yield from _requests_core(base, games)
    # two roots of one length: core/'s pick is the set's hash order
    for names in (["b/.trex/d3d9.dll", "a/.trex/d3d9.dll"], ["zz/.trex/d3d9.dll", "aa/.trex/d3d9.dll", "x"]):
        yield {"op": "remix_root", "names": names}
