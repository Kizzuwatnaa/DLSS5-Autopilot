r"""core/mfg.py against the port: whether the game ships frame generation
(the bounded walk, our own manifest, backups), which proxy name the loader
can take, an existing loader's plugins folder (#137), the release
resolvers on recorded and hand-made GitHub answers (#141: a newer layout is
not taken on trust), the zip checks made before the first write, the whole
install on scratch game folders, and taking it back out.

A question with "dir" runs in its own side folder (games.side) on a fake
network ("net", rustdiff.net.FakeNet), the download cache at {side}\cache;
the answer is every step's result and log, the URLs asked for, and every
byte left in the folder. The game folders on this machine are only read.
"""
from __future__ import annotations

import hashlib
import io
import json
import os
import shutil
import time
import urllib.request
import zipfile
from pathlib import Path

from core import dlss, mfg, net, optiscaler, pe, sources

from . import make_pe
from .games import side
from .net import FakeNet

LONG = 4096
U = "\u00f6zel \u0130\u015f"


def _err(e: BaseException) -> dict:
    return {"err": type(e).__name__, "msg": str(e)}


def _r(fn):
    try:
        return {"ok": fn()}
    except Exception as e:      # an uncaught exception is an answer too
        return _err(e)


def _P(v):
    return Path(v) if isinstance(v, str) else None


def _step(s: dict):
    op = s["op"]
    lines: list[str] = []
    log = lambda m: lines.append(str(m))   # noqa: E731
    if op == "ours":
        out = _r(lambda: sorted(mfg._ours(Path(s["dir"]))))
    elif op == "has_dlssg":
        out = _r(lambda: mfg.has_dlssg(Path(s["game"]), _P(s.get("install")), s.get("written") or []))
    elif op == "find":
        out = {"ok": dlss.find_dlss_files(Path(s["game"]), names=mfg.DLSSG_FILES)}
    elif op == "applies":
        out = _r(lambda: list(mfg.applies(s.get("sm"), s.get("api"), Path(s["install"]), _P(s.get("game")))))
    elif op == "free_for_loader":
        out = _r(lambda: mfg.free_for_loader(Path(s["dir"]), s["name"], set(s.get("ours") or [])))
    elif op == "loader_name":
        out = _r(lambda: mfg.loader_name(_P(s.get("exe")), set(s.get("taken") or []), _P(s.get("exe_dir")),
                                         set(s.get("ours") or [])))
    elif op == "existing_plugins":
        out = _r(lambda: (lambda p: None if p is None else str(p))(mfg.existing_plugins(Path(s["dir"]))))
    elif op == "is_loader":
        out = {"ok": mfg.is_loader(Path(s["path"]))}
    elif op == "ini_set":
        out = {"ok": optiscaler._ini_set(s["text"], s["section"], dict(s["values"]))}
    elif op == "check_zip":
        out = _r(lambda: mfg._check_zip(Path(s["zip"]), s["names"], s["what"]))
    elif op == "resolve":
        out = _r(lambda: list(mfg.resolve()))
    elif op == "resolve_loader":
        out = _r(lambda: list(mfg.resolve_loader()))
    elif op == "install":
        out = _r(lambda: list(mfg.install(Path(s["exe_dir"]), _P(s.get("exe")), log,
                                          taken=set(s.get("taken") or []),
                                          preinstalled=s.get("preinstalled") or [])))
    elif op == "remove_leftovers":
        out = _r(lambda: mfg.remove_leftovers(Path(s["exe_dir"]), s.get("preinstalled") or [], log))
    else:
        return {"err": f"unknown step {op}"}
    if op in ("install", "remove_leftovers"):
        out["log"] = lines
    return out


def _shorten(out: dict) -> dict:
    for f in out.get("files") or []:
        h = f[1]
        if isinstance(h, str) and len(h) > LONG:
            f[1] = f"sha:{hashlib.sha256(h.encode()).hexdigest()[:16]}:{len(h) // 2}"
    return out


def py_answer(req: dict):
    if req["op"] == "consts":
        return {"ok": {
            "API": mfg.API, "ASSET_PREFIX": mfg.ASSET_PREFIX, "PIN_TAG": mfg.PIN_TAG, "PIN_API": mfg.PIN_API,
            "LOADER_API": mfg.LOADER_API, "LOADER_ASSET": mfg.LOADER_ASSET, "FILES": list(mfg.FILES),
            "UI_ADDON": mfg.UI_ADDON, "LOADER_DLL": mfg.LOADER_DLL, "LOADER_NAMES": list(mfg.LOADER_NAMES),
            "GLOBAL_SETS": [list(kv) for kv in mfg.GLOBAL_SETS.items()],
            "BACKUP_SUFFIX": mfg.BACKUP_SUFFIX, "MANIFEST": mfg.MANIFEST, "ADA": mfg.ADA,
            "DLSSG_FILES": list(mfg.DLSSG_FILES), "PLUGINS_DIR": mfg.PLUGINS_DIR,
            "PLUGIN_FILES": list(mfg.PLUGIN_FILES), "same_backup_suffix": True}}
    if "dir" not in req:
        return {"ok": [_step(s) for s in req["steps"]]}
    with side(req) as (r, box):
        root = Path(r["dir"]) / "py"
        for rel, src in r.get("copies") or []:
            (root / rel).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(src, root / rel)
        fake = FakeNet(r.get("net"), r.get("default"))
        saved = (urllib.request.urlopen, time.sleep, net.CACHE, sources._API_CACHE,
                 sources.last_fallback, sources._CATALOG_CACHE, sources._NVIDIA_CACHE)
        urllib.request.urlopen = fake.urlopen
        time.sleep = fake.sleep
        net.CACHE = root / "cache"
        sources._API_CACHE = root / "api"
        sources.last_fallback = None
        sources._CATALOG_CACHE = sources._NVIDIA_CACHE = None
        try:
            steps = [_step(s) for s in r["steps"]]
            box["a"] = {"steps": steps, "calls": [c["url"] for c in fake.calls], "sleeps": fake.sleeps,
                        "fallback": sources.last_fallback}
        finally:
            (urllib.request.urlopen, time.sleep, net.CACHE, sources._API_CACHE,
             sources.last_fallback, sources._CATALOG_CACHE, sources._NVIDIA_CACHE) = saved
    return _shorten(box["out"])


# ---------------------------------------------------------------- fixtures

def _zip(members: dict) -> bytes:
    b = io.BytesIO()
    with zipfile.ZipFile(b, "w", zipfile.ZIP_DEFLATED) as z:
        for n, data in members.items():
            if n.endswith("/"):
                z.writestr(zipfile.ZipInfo(n), b"")
            else:
                z.writestr(n, data)
    return b.getvalue()


def _loader_bytes(base: Path, what=b"Ultimate ASI Loader") -> bytes:
    p = make_pe(base / "_pe" / "loader.dll", blob=what + b" v9.7.4\0", pad=300 * 1024)
    return p.read_bytes()


def _recorded(name: str):
    p = Path(os.environ.get("LOCALAPPDATA", "")) / "dlss5-autopilot" / "api-cache" / name
    try:
        return json.loads(p.read_text(encoding="utf8"))
    except (OSError, ValueError):
        return None


def requests(base: Path, games: list[Path]):
    yield {"op": "consts"}
    H = lambda b: b.hex()   # noqa: E731
    S = "{side}"
    G = S + "\\game"
    dir_ = str(base / "q")
    core_ = b"MZ core" + b"\0" * 64
    asi = b"MZ asi" + b"\0" * 64
    ui = b"MZ ui addon" + b"\0" * 64
    loader = _loader_bytes(base)
    good = _zip({"RTX40MFGCore.dll": core_, "RTX40MFG.asi": asi, "RTX40MFG-UI.addon64": ui,
                 "global.ini": b"[GlobalSets]\r\nLoadPlugins=1\r\n", "README.md": b"r"})
    nested = _zip({"pkg/": b"", "pkg/x64/RTX40MFGCore.DLL": core_, "pkg/x64/rtx40mfg.asi": asi,
                   "pkg/RTX40MFG-UI.ADDON64": ui, "pkg/RTX40MFG.asi/": b""})
    noasi = _zip({"RTX40MFGCore.dll": core_, "RTX40MFG-UI.addon64": ui})
    newlayout = _zip({"RTXMFG.dll": core_, "README.md": b"r"})
    lzip = _zip({"dinput8.dll": loader})
    lzip_bad = _zip({"version.dll": loader})
    lzip_deep = _zip({"x64/DINPUT8.DLL": loader, "x86/dinput8.dll": b"MZ32"})
    # starts like a zip, has an end record, but its directory is nowhere
    eocd = b"PK\x05\x06" + b"\0" * 4 + (1).to_bytes(2, "little") * 2 + (46).to_bytes(4, "little") \
        + (0x7FFFFF00).to_bytes(4, "little") + b"\0\0"
    badcd = b"PK\x03\x04" + b"\0" * 40 + eocd

    PIN = mfg.PIN_API
    LIST = mfg.API
    LAPI = mfg.LOADER_API
    UZ = "https://dl.example/unlock.zip"
    LZ = "https://dl.example/loader.zip"

    def J(v):
        return {"body": json.dumps(v)}

    def pin(url=UZ, tag="v1.2.1", name="Universal-RTX-40-MFG-Unlock-v1.2.1.zip"):
        return J({"tag_name": tag, "assets": [{"name": name, "browser_download_url": url}]})

    lrel = J({"tag_name": "v9.7.4", "assets": [{"name": "Ultimate-ASI-Loader.zip", "browser_download_url": "x"},
                                               {"name": "Ultimate-ASI-Loader_x64.zip", "browser_download_url": LZ}]})
    E404 = {"exc": {"cls": "HTTPError", "code": 404, "msg": "Not Found"}}
    std_net = {PIN: pin(), LAPI: lrel, UZ: {"hex": H(good)}, LZ: {"hex": H(lzip)}}

    def ask(files, steps, netmap=None, attrs=None, copies=None):
        return {"op": "steps", "dir": dir_, "files": list(files), "attrs": attrs or [], "copies": copies or [],
                "net": std_net if netmap is None else netmap, "steps": steps}

    # ---- the resolvers
    rec_list = _recorded("d7ab5b1b251dd6e20da75515d635daa4.json")
    rec_list2 = _recorded("677689dfefc7525ad359deb0d4b209b3.json")
    rec_loader = _recorded("88ecb1a97514da99952060707e931316.json")
    lists = [
        [], {}, "x", 5, None,
        [{"tag_name": "v2", "published_at": "2026-02", "assets": [{"name": "RTXMFG-v2.zip", "browser_download_url": "u"}]},
         {"tag_name": "v1.2.1", "published_at": "2025-01", "assets": [{"name": "Universal-RTX-40-MFG-Unlock-v1.2.1.zip",
                                                                       "browser_download_url": UZ}]}],
        [{"tag_name": "d", "draft": True, "assets": [{"name": "universal-rtx-40-mfg-unlock.zip", "browser_download_url": "d"}]},
         {"tag_name": "p", "prerelease": 1, "assets": [{"name": "universal-rtx-40-mfg-unlock.zip", "browser_download_url": "p"}]},
         {"tag_name": "ok", "assets": [{"name": "UNIVERSAL-RTX-40-MFG-UNLOCK-X.ZIP", "browser_download_url": "k"}]}],
        [{"tag_name": "a", "published_at": None, "assets": [{"name": "universal-rtx-40-mfg-unlock-a.zip", "browser_download_url": "a"}]},
         {"tag_name": "b", "published_at": "2026", "assets": [{"name": "universal-rtx-40-mfg-unlock-b.zip", "browser_download_url": "b"}]},
         {"tag_name": "c", "published_at": "2026", "assets": [{"name": "universal-rtx-40-mfg-unlock-c.zip", "browser_download_url": "c"}]}],
        [{"tag_name": "a", "published_at": 5}, {"tag_name": "b", "published_at": "2026"}],
        [{"tag_name": 7, "assets": [{"name": "RTXMFG.zip"}]}],
        [{"assets": [{"name": "universal-rtx-40-mfg-unlock.zip", "browser_download_url": ""}]}],
        [{"tag_name": None, "assets": [{"name": "universal-rtx-40-mfg-unlock.zip", "browser_download_url": 5}]}],
        [{"tag_name": "s", "assets": "abc"}],
        [{"tag_name": "n", "assets": 5}],
        [{"tag_name": "n", "assets": None}, 3, "x"],
        [{"tag_name": "z", "assets": [{"name": None, "browser_download_url": "q"}, {"name": 5}]}],
        {"tag_name": "single", "assets": [{"name": "Universal-RTX-40-MFG-Unlock.zip", "browser_download_url": "s"}]},
    ]
    if isinstance(rec_list, list):
        lists.append(rec_list)
    if isinstance(rec_list2, list):
        lists.append(rec_list2)
        lists.append([r for r in rec_list2 if r.get("tag_name") != "v1.2.1"])
    pins = [pin(), E404, {"exc": {"cls": "URLError", "reason": "down"}}, J([1]), J("x"), J({}), J({"assets": None}),
            J({"assets": "ab"}), J({"assets": 5}), J({"assets": [5]}), J({"assets": [{"name": "nope.zip"}]}),
            J({"tag_name": None, "assets": [{"name": "Universal-RTX-40-MFG-Unlock-v1.2.1.zip", "browser_download_url": UZ}]}),
            J({"assets": [{"name": "Universal-RTX-40-MFG-Unlock-v1.2.1.zip", "browser_download_url": UZ}]}),
            J({"tag_name": 1.5, "assets": [{"name": "universal-rtx-40-mfg-unlock.ZIP", "browser_download_url": [UZ]}]}),
            {"body": "not json"}, {"hex": "ff fe".replace(" ", "")}, {"status": 200, "body": ""}]
    for p in pins:
        yield ask([], [{"op": "resolve"}], {PIN: p, LIST: E404})
    for lst in lists:
        yield ask([], [{"op": "resolve"}], {PIN: E404, LIST: J(lst)})
    yield ask([], [{"op": "resolve"}], {PIN: E404, LIST: {"exc": {"cls": "HTTPError", "code": 503, "msg": "busy"}}})
    yield ask([], [{"op": "resolve"}], {PIN: E404})
    lrels = [lrel, E404, J([]), J({}), J({"assets": None}), J({"tag_name": "t", "assets": [{"name": "Ultimate-ASI-Loader_x64.zip"}]}),
             J({"tag_name": "t", "assets": [{"name": "x"}]}), J({"assets": [3]}), J({"assets": "abc"})]
    if isinstance(rec_loader, dict):
        lrels.append(J(rec_loader))
    for lr in lrels:
        yield ask([], [{"op": "resolve_loader"}], {LAPI: lr})

    # ---- the zip checks
    zips = {"good": good, "nested": nested, "noasi": noasi, "new": newlayout, "badcd": badcd, "eocd": eocd,
            "text": b"not a zip at all", "empty": b"", "loader": lzip, "lbad": lzip_bad}
    zfiles = [[f"z/{k}.zip", H(v)] for k, v in zips.items()] + [["z/dir.zip/", ""]]
    for k in list(zips) + ["dir", "missing"]:
        yield ask(zfiles, [{"op": "check_zip", "zip": S + f"\\z\\{k}.zip", "names": list(mfg.FILES), "what": "RTX40MFG-Unlock v1"},
                           {"op": "check_zip", "zip": S + f"\\z\\{k}.zip", "names": ["dinput8.dll"], "what": "Ultimate ASI Loader t"}])

    # ---- ini_set
    texts = ["", "\n", "a=1", "[GlobalSets]", "[GlobalSets]\nLoadPlugins=0\n\n\n[Other]\nx=1\n",
             "[globalsets]\n; c\n# d\nloadplugins = 0\nLoadPlugins=5\nnokey\n=v\n", "[Other]\nx=1",
             "[Other]\nx=1\n\n", "[GlobalSets]\nLoadPlugins=0\n[Other]\n[GlobalSets]\nLoadFromScriptsOnly=0\n",
             "\ufeff[GlobalSets]\nLoadPlugins=0\n", "  [GlobalSets]  \n  LoadPlugins = 0  \n",
             "[GlobalSets]\x0bLoadPlugins=0\x85x=1\u2028[B]\x1cy=2", "[]\n[x]\n[", "[GlobalSets]\n\n\n",
             "[\u0130]\n", "[GlobalSets]\r\nLoadPlugins=0\r\n"]
    for t in texts:
        for sec in ("GlobalSets", "GLOBALSETS", "\u0130", "i\u0307"):
            yield {"op": "steps", "steps": [{"op": "ini_set", "text": t, "section": sec,
                                             "values": [list(kv) for kv in mfg.GLOBAL_SETS.items()]}]}
        yield {"op": "steps", "steps": [{"op": "ini_set", "text": t, "section": "GlobalSets",
                                         "values": [["LoadPlugins", "1"], ["loadplugins", "2"]]}]}

    # ---- the manifest, the walk, has_dlssg, applies
    SL = "Engine/Plugins/Runtime/Nvidia/Streamline/Binaries/ThirdParty/Win64/"
    mans = [None, "{}", '{"files": ["nvngx_dlssg.dll"]}', '{"files": ["a\\\\b\\\\NVNGX_DLSSG.DLL", 5]}',
            '{"files": "x"}', '{"files": 5}', '{"files": {"sl.dlss_g.dll": 1}}', "[1]", '"s"', "{bad",
            "\ufeff{}", '{"files": null}', "[" * 5000 + "]" * 5000, "[" * 2000 + "]" * 2000, '{"files": [' + '"x",' * 3 + '"sl.dlss_g.dll"]}']
    layouts = {
        "root": [["game/nvngx_dlssg.dll", "TEXT:x"]],
        "unreal": [["game/" + SL + "sl.dlss_g.dll", "TEXT:x"]],
        "deep": [["game/" + "a/" * 9 + "nvngx_dlssg.dll", "TEXT:x"]],
        "deep8": [["game/" + "a/" * 8 + "nvngx_dlssg.dll", "TEXT:x"]],
        "data": [["game/data/streamline/nvngx_dlssg.dll", "TEXT:x"], ["game/data/other/nvngx_dlssg.dll", "TEXT:x"]],
        "content": [["game/content/x/nvngx_dlssg.dll", "TEXT:x"], ["game/Content/Bin/sl.dlss_g.dll", "TEXT:x"]],
        "dot": [["game/.git/nvngx_dlssg.dll", "TEXT:x"], ["game/x/NVNGX_DLSSG.DLL", "TEXT:x"]],
        "many": [[f"game/d{i}/nvngx_dlssg.dll", "TEXT:x"] for i in range(9)],
        "backup": [["game/nvngx_dlssg.dll", "TEXT:x"], ["game/nvngx_dlssg.dll.dlss5-autopilot-backup", "TEXT:y"]],
        "both": [["game/sl.dlss_g.dll", "TEXT:x"], ["game/bin/nvngx_dlssg.dll", "TEXT:y"]],
        "none": [["game/nvngx_dlss.dll", "TEXT:x"]],
        "uni": [["game/" + U + "/nvngx_dlssg.dll", "TEXT:x"]],
        "dirnamed": [["game/nvngx_dlssg.dll/", ""], ["game/x/sl.dlss_g.dll", "TEXT:x"]],
    }
    for lk, files in layouts.items():
        for mi, man in enumerate(mans):
            if mi > 4 and lk not in ("root", "backup", "both"):
                continue
            fs = files + ([["game/dlss5-autopilot.json", "TEXT:" + man]] if man is not None else [])
            steps = [{"op": "ours", "dir": G}, {"op": "find", "game": G},
                     {"op": "has_dlssg", "game": G, "install": G},
                     {"op": "has_dlssg", "game": G},
                     {"op": "has_dlssg", "game": G, "install": G, "written": ["x\\nvngx_dlssg.dll", 5, "SL.DLSS_G.DLL"]}]
            for sm in (89, 89.0, 90, None, "89", True):
                for api in ("DX12", "Vulkan", "DX11", None, 12):
                    if sm != 89 and api != "DX12":
                        continue
                    steps.append({"op": "applies", "sm": sm, "api": api, "install": G, "game": G})
            steps.append({"op": "applies", "sm": 89, "api": "DX12", "install": G})
            steps.append({"op": "applies", "sm": 89, "api": "DX12", "install": G + "\\missing", "game": G})
            yield ask(fs, steps, {})
    yield ask([], [{"op": "has_dlssg", "game": G + "\\missing", "install": G}, {"op": "find", "game": ""},
                   {"op": "has_dlssg", "game": "", "install": ""}], {})

    # ---- names, plugins, loaders
    exe_d8 = H(make_pe(base / "_pe" / "d8.exe", imports=["kernel32.dll", "DINPUT8.dll"]).read_bytes())
    exe_v = H(make_pe(base / "_pe" / "v.exe", imports=["kernel32.dll", "version.dll", "winmm.dll"]).read_bytes())
    exe_all = H(make_pe(base / "_pe" / "all.exe", imports=["dinput8.dll", "version.dll", "winmm.dll"]).read_bytes())
    exe_none = H(make_pe(base / "_pe" / "n.exe", imports=["kernel32.dll", "d3d12.dll"]).read_bytes())
    exe_delay = H(make_pe(base / "_pe" / "dl.exe", imports=["kernel32.dll"], delay=["dinput8.dll"]).read_bytes())
    exe_32 = H(make_pe(base / "_pe" / "32.exe", bits=32, imports=["dinput8.dll"]).read_bytes())
    other = H(b"MZ another mod" + b"\0" * 300000)
    small_loader = H(b"MZ Ultimate ASI Loader")
    LD = H(loader)
    exes = {"d8": exe_d8, "v": exe_v, "all": exe_all, "none": exe_none, "delay": exe_delay, "32": exe_32,
            "text": H(b"not a pe")}
    rooms = {
        "clean": [],
        "d8other": [["game/dinput8.dll", other]],
        "d8loader": [["game/dinput8.dll", LD]],
        "d8small": [["game/dinput8.dll", small_loader]],
        "alltaken": [["game/dinput8.dll", other], ["game/version.dll", other], ["game/winmm.dll", other]],
        "cet": [["game/version.dll", other], ["game/plugins/cyber_engine_tweaks.asi", "TEXT:asi"]],
        "cetempty": [["game/version.dll", other], ["game/plugins/", ""]],
        "cetnoasi": [["game/version.dll", other], ["game/plugins/readme.txt", "TEXT:t"], ["game/plugins/x.ASI/", ""]],
        "plugonly": [["game/plugins/a.asi", "TEXT:asi"]],
        "plugfile": [["game/version.dll", other], ["game/plugins", "TEXT:file"]],
        "d8dir": [["game/dinput8.dll/", ""]],
    }
    for rk, files in rooms.items():
        for ek, eh in exes.items():
            fs = files + [["game/game.exe", eh], ["game/", ""]]
            steps = [{"op": "loader_name", "exe": G + "\\game.exe"},
                     {"op": "loader_name", "exe": G + "\\game.exe", "exe_dir": G},
                     {"op": "loader_name", "exe": G + "\\game.exe", "exe_dir": G, "taken": ["dinput8.dll"]},
                     {"op": "loader_name", "exe": G + "\\game.exe", "exe_dir": G, "ours": ["DINPUT8.dll", "version.dll"]},
                     {"op": "loader_name", "exe": None, "exe_dir": G},
                     {"op": "loader_name", "exe": G + "\\missing.exe", "exe_dir": G},
                     {"op": "existing_plugins", "dir": G}]
            for n in mfg.LOADER_NAMES:
                steps.append({"op": "free_for_loader", "dir": G, "name": n})
                steps.append({"op": "free_for_loader", "dir": G, "name": n, "ours": [n.upper()]})
                steps.append({"op": "is_loader", "path": G + "\\" + n})
            yield ask(fs, steps, {})

    # ---- the whole install, on scratch game folders
    P = mfg.BACKUP_SUFFIX
    inis = {"none": None, "plain": "[Other]\r\nx=1\r\n", "global": "[GlobalSets]\r\nLoadPlugins=0\r\nKeep=me\r\n",
            "bom": "\ufeff[GlobalSets]\nLoadPlugins=0\n", "bad": None, "utf16": None}
    install_cases = []
    for rk, files in rooms.items():
        for ek in ("d8", "v", "all", "none"):
            install_cases.append((rk, files + [["game/game.exe", exes[ek]]], {}, None))
    for ik, it in inis.items():
        extra = []
        if it is not None:
            extra = [["game/dinput8.ini", "TEXT:" + it]]
        elif ik == "bad":
            extra = [["game/dinput8.ini", H(b"[GlobalSets]\nX=\xff\xfe\xc3(\n")]]
        elif ik == "utf16":
            extra = [["game/dinput8.ini", H("[GlobalSets]\r\nLoadPlugins=0\r\n".encode("utf-16"))]]
        for pre in ([], ["dinput8.dll"], ["dinput8.dll", "DINPUT8.INI"], ["RTX40MFG.asi", "x\\dinput8.ini"]):
            install_cases.append(("ini-" + ik, extra + [["game/dinput8.dll", LD], ["game/game.exe", exe_d8]],
                                  {"preinstalled": pre}, None))
    install_cases += [
        ("bakthere", [["game/dinput8.dll", LD], ["game/dinput8.dll" + P, "TEXT:mine"], ["game/game.exe", exe_d8]], {}, None),
        ("taken", [["game/game.exe", exe_all]], {"taken": ["dinput8.dll"]}, None),
        ("taken2", [["game/game.exe", exe_all]], {"taken": ["dinput8.dll", "version.dll", "winmm.dll"]}, None),
        ("noexe", [], {"exe": None}, None),
        ("missingexe", [], {"exe": G + "\\gone.exe"}, None),
        ("ro-ini", [["game/dinput8.ini", "TEXT:[GlobalSets]\n"], ["game/game.exe", exe_d8]], {},
         [["game/dinput8.ini", True, False]]),
        ("hidden-ini", [["game/dinput8.ini", "TEXT:[GlobalSets]\n"], ["game/game.exe", exe_d8]], {},
         [["game/dinput8.ini", False, True]]),
        ("hidden-loader", [["game/dinput8.dll", LD], ["game/game.exe", exe_d8]], {},
         [["game/dinput8.dll", False, True]]),
        ("ro-core", [["game/RTX40MFGCore.dll", "TEXT:old"], ["game/game.exe", exe_d8]], {},
         [["game/RTX40MFGCore.dll", True, False]]),
        ("ini-dir", [["game/dinput8.ini/", ""], ["game/game.exe", exe_d8]], {}, None),
        ("bak-dir", [["game/dinput8.dll", LD], ["game/dinput8.dll" + P + "/", ""], ["game/game.exe", exe_d8]], {}, None),
        ("cet-ro", [["game/version.dll", other], ["game/plugins/a.asi", "TEXT:asi"],
                    ["game/plugins/RTX40MFG.asi", "TEXT:old"], ["game/game.exe", exe_v]], {},
         [["game/plugins/RTX40MFG.asi", True, False]]),
        ("uni", [["game/" + U + "/game.exe", exe_d8]], {"exe_dir": G + "\\" + U, "exe": G + "\\" + U + "\\game.exe"}, None),
    ]
    for name, files, kw, attrs in install_cases:
        st = {"op": "install", "exe_dir": kw.get("exe_dir", G), "exe": kw.get("exe", G + "\\game.exe"),
              "taken": kw.get("taken", []), "preinstalled": kw.get("preinstalled", [])}
        yield ask(files + [["game/", ""]], [st], attrs=attrs)
    # the network and the release shape, on the plain case and the plugins one
    fs_plain = [["game/game.exe", exe_d8], ["game/", ""]]
    fs_cet = rooms["cet"] + [["game/game.exe", exe_v], ["game/", ""]]
    st = {"op": "install", "exe_dir": G, "exe": G + "\\game.exe"}
    nets = [
        {PIN: pin(), LAPI: lrel, UZ: {"hex": H(nested)}, LZ: {"hex": H(lzip_deep)}},
        {PIN: pin(), LAPI: lrel, UZ: {"hex": H(noasi)}, LZ: {"hex": H(lzip)}},
        {PIN: pin(), LAPI: lrel, UZ: {"hex": H(good)}, LZ: {"hex": H(lzip_bad)}},
        {PIN: pin(), LAPI: lrel, UZ: {"hex": H(badcd)}, LZ: {"hex": H(lzip)}},
        {PIN: pin(), LAPI: lrel, UZ: {"hex": H(b"<html>portal</html>")}, LZ: {"hex": H(lzip)}},
        {PIN: pin(), LAPI: lrel, UZ: E404, LZ: {"hex": H(lzip)}},
        {PIN: pin(), LAPI: lrel, UZ: {"hex": H(good)}, LZ: E404},
        {PIN: pin(), LAPI: E404, UZ: {"hex": H(good)}},
        {PIN: pin(), LAPI: J({"tag_name": "t", "assets": []}), UZ: {"hex": H(good)}},
        {PIN: E404, LIST: J(lists[5]), LAPI: lrel, UZ: {"hex": H(good)}, LZ: {"hex": H(lzip)}},
        {PIN: E404, LIST: J([{"tag_name": "v9", "assets": [{"name": "RTXMFG-v9.zip", "browser_download_url": UZ}]}])},
        {PIN: pin(url=5, tag=3), LAPI: lrel, "5": {"hex": H(good)}, LZ: {"hex": H(lzip)}},
        {PIN: pin(tag="../x"), LAPI: lrel, UZ: {"hex": H(good)}, LZ: {"hex": H(lzip)}},
        {PIN: pin(tag="v:1"), LAPI: lrel, UZ: {"hex": H(good)}, LZ: {"hex": H(lzip)}},
        {PIN: pin(), LAPI: J({"tag_name": None, "assets": [{"name": "Ultimate-ASI-Loader_x64.zip", "browser_download_url": LZ}]}),
         UZ: {"hex": H(good)}, LZ: {"hex": H(lzip)}},
    ]
    for nm in nets:
        yield ask(fs_plain, [st], nm)
        yield ask(fs_cet, [st], nm)
    # a cached archive is used as it is, a cut one fetched again (#140)
    yield ask(fs_plain + [["cache/RTX40MFG-Unlock-v1.2.1.zip", H(good)],
                          ["cache/Ultimate-ASI-Loader-v9.7.4_x64.zip", H(lzip)]], [st], {PIN: pin(), LAPI: lrel})
    yield ask(fs_plain + [["cache/RTX40MFG-Unlock-v1.2.1.zip", H(good[:40])]], [st])
    # the real archives in this machine's cache, copied in
    real = Path(os.environ.get("LOCALAPPDATA", "")) / "dlss5-autopilot" / "cache"
    ru, rl = real / "RTX40MFG-Unlock-v1.2.1.zip", real / "Ultimate-ASI-Loader-v9.7.4_x64.zip"
    if ru.is_file() and rl.is_file():
        cp = [["cache/" + ru.name, str(ru)], ["cache/" + rl.name, str(rl)]]
        for fs in (fs_plain, fs_cet, fs_plain + [["game/dinput8.ini", "TEXT:[GlobalSets]\r\nLoadPlugins=0\r\n"]]):
            yield ask(fs, [st, {"op": "is_loader", "path": G + "\\dinput8.dll"},
                           {"op": "loader_name", "exe": G + "\\game.exe", "exe_dir": G},
                           {"op": "remove_leftovers", "exe_dir": G,
                            "preinstalled": list(mfg.FILES) + ["dinput8.dll", "dinput8.ini", "plugins/RTX40MFG.asi",
                                                               "plugins/RTX40MFGCore.dll"]}],
                      {PIN: pin(url="https://github.com/x/u.zip"), LAPI: lrel}, copies=cp)
    # install twice, then out again: the second run is a reinstall of ours
    yield ask(fs_plain + [["game/dinput8.dll", LD]],
              [st, dict(st, preinstalled=list(mfg.FILES) + ["dinput8.dll", "dinput8.ini", "dinput8.dll" + P]),
               {"op": "remove_leftovers", "exe_dir": G,
                "preinstalled": list(mfg.FILES) + ["dinput8.dll", "dinput8.ini", "dinput8.dll" + P]}])

    # ---- remove_leftovers
    placed = [["game/" + n, "TEXT:" + n] for n in mfg.FILES] + [["game/dinput8.dll", LD], ["game/dinput8.ini", "TEXT:i"]]
    pres = [[], ["dinput8.dll"], list(mfg.FILES), list(mfg.FILES) + ["dinput8.dll"],
            list(mfg.FILES) + ["DINPUT8.DLL", "Dinput8.ini", "version.dll"], ["plugins\\RTX40MFG.asi"],
            ["rtx40mfg.asi", "winmm.dll", "winmm.ini"], [5, "RTX40MFG.asi"]]
    for pre in pres:
        yield ask(placed + [["game/", ""]], [{"op": "remove_leftovers", "exe_dir": G, "preinstalled": pre}])
        yield ask(placed + [["game/dinput8.dll" + P, "TEXT:mine"]],
                  [{"op": "remove_leftovers", "exe_dir": G, "preinstalled": pre}])
    yield ask(placed + [["game/version.dll" + P, "TEXT:mine"], ["game/plugins/RTX40MFG.asi", "TEXT:a"],
                        ["game/plugins/RTX40MFGCore.dll", "TEXT:c"]],
              [{"op": "remove_leftovers", "exe_dir": G,
                "preinstalled": ["plugins/RTX40MFG.asi", "plugins\\RTX40MFGCore.dll", "version.dll", "RTX40MFG-UI.addon64"]}])
    yield ask(placed, [{"op": "remove_leftovers", "exe_dir": G, "preinstalled": list(mfg.FILES) + ["dinput8.dll"]}],
              attrs=[["game/RTX40MFG.asi", True, False], ["game/dinput8.dll", True, False]])
    yield ask(placed + [["game/dinput8.dll" + P, "TEXT:mine"]],
              [{"op": "remove_leftovers", "exe_dir": G, "preinstalled": list(mfg.FILES) + ["dinput8.dll", "dinput8.ini"]}],
              attrs=[["game/dinput8.ini", True, False]])
    yield ask([["game/RTX40MFG.asi/", ""], ["game/dinput8.dll/", ""], ["game/dinput8.dll" + P, "TEXT:mine"]],
              [{"op": "remove_leftovers", "exe_dir": G, "preinstalled": list(mfg.FILES) + ["dinput8.dll"]}])

    # ---- the game folders on this machine, read only
    for g in games:
        steps = [{"op": "ours", "dir": str(g)}, {"op": "has_dlssg", "game": str(g), "install": str(g)},
                 {"op": "applies", "sm": 89, "api": "DX12", "install": str(g), "game": str(g)},
                 {"op": "existing_plugins", "dir": str(g)}]
        try:
            exes_here = [str(x) for x in pe.find_game_exes(g)[:3]]
        except Exception:
            exes_here = []
        for ex in exes_here:
            d = str(Path(ex).parent)
            steps.append({"op": "loader_name", "exe": ex, "exe_dir": d})
            steps.append({"op": "loader_name", "exe": ex})
            steps.append({"op": "existing_plugins", "dir": d})
            steps.append({"op": "has_dlssg", "game": str(g), "install": d})
            for n in mfg.LOADER_NAMES:
                steps.append({"op": "free_for_loader", "dir": d, "name": n})
                steps.append({"op": "is_loader", "path": str(Path(d) / n)})
        yield {"op": "steps", "steps": steps}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
# Recorded proofs for the questions that are the same on every run
# (rustdiff/fixed/mfg.json); install questions carry freshly built zips, so
# their fix is checked against this twin of mfg.install instead:
# mfg-partial (a failure takes back out what the call created, and puts a
# loader it backed up back) and mfg-tag-name (a cache name never holds a
# character Windows refuses).
import contextlib  # noqa: E402

_BAD = '<>:"/\\|?*'


@contextlib.contextmanager
def _patched():
    o_install, o_download = mfg.install, net.download

    def download(url, fname, *a, **k):
        fname = "".join("_" if c in _BAD or ord(c) < 32 else c for c in fname)
        return o_download(url, fname, *a, **k)

    def install(exe_dir, exe, log=None, taken=frozenset(), preinstalled=()):
        exe_dir = Path(exe_dir)
        before = {q for q in exe_dir.rglob("*")} if exe_dir.is_dir() else set()
        baks = {q for q in before if q.name.endswith(mfg.BACKUP_SUFFIX)}
        try:
            return o_install(exe_dir, exe, log, taken=taken, preinstalled=preinstalled)
        except BaseException:
            now = {q for q in exe_dir.rglob("*")} if exe_dir.is_dir() else set()
            for q in sorted(now - before, reverse=True):
                if q.is_file():
                    if q.name.endswith(mfg.BACKUP_SUFFIX) and q not in baks:
                        dest = q.with_name(q.name[:-len(mfg.BACKUP_SUFFIX)])
                        try:
                            if not (dest.is_file() and dest.read_bytes() == q.read_bytes()):
                                shutil.copyfile(q, dest)
                        except OSError:
                            continue
                    try:
                        q.unlink()
                    except OSError:
                        pass
            raise
    mfg.install, net.download = install, download
    try:
        yield
    finally:
        mfg.install, net.download = o_install, o_download


def py_fixed(req):
    if not any(st.get("op") == "install" for st in req.get("steps") or []) or "dir" not in req:
        return None
    r = dict(req, dir=req["dir"] + "_fx")
    with _patched():
        ans = py_answer(r)
    tags = json.dumps(req.get("net") or {})
    fid = "mfg-tag-name" if any(c in tags for c in (':1"', "..\\\\x", '../x')) else "mfg-partial"
    return {"id": fid, "ans": ans}


def FIXED(base):
    from . import load_fixed
    return [p for p in load_fixed("mfg", base)
            if not any(st.get("op") == "install" for st in p["req"].get("steps") or [])]
