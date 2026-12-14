r"""core/optiscaler.py against the port: build and asset selection over
recorded and hand-made GitHub answers (#196 #231 #364: variants, renamed
variants, a different program on the release page, drafts, nightly, wrong
JSON types), the cache name, the .7z path (7-Zip, tar.exe, the hash-pinned
7zr.exe, a full drive) on a fake machine, the _unpacked cache, install()
over real zip archives into game folders with OptiScaler already there
under another name and pre-0.9 leftovers, and the exact OptiScaler.ini
bytes every writer leaves over every existing-ini shape (BOM, CRLF, lone
CR, UTF-16, not UTF-8, [DLSSNR], doubled sections, read-only, hidden).

The network is the fake in rustdiff/net.py; subprocess.run, shutil.which,
shutil.disk_usage and sources.SEVEN_ZR are replaced for one question.
Game folders on this machine are only read (find_existing, find_legacy,
suggest_proxy).
"""
from __future__ import annotations

import hashlib
import io
import json
import os
import shutil
import types
import zipfile
from pathlib import Path

from core import gpu, log, optiscaler as osc, prefs, sources

from .net import E, _ok, _x, build_exc, run

GH = "https://github.com"


# ----------------------------------------------------------------- the fake machine

class FakeSys:
    def __init__(self, spec: dict | None):
        self.spec = spec or {}
        self.runs: list = []

    def run(self, args, capture_output=True, text=True, creationflags=0, encoding=None, errors=None):
        args = [str(a) for a in args]
        self.runs.append(args)
        lst = self.spec.get("runs") or []
        s = lst[min(len(self.runs) - 1, len(lst) - 1)] if lst else {}
        if "exc" in s:
            raise build_exc(s["exc"])
        dest = None
        for j, a in enumerate(args):
            if a.startswith("-o"):
                dest = a[2:]
            if a == "-C" and j + 1 < len(args):
                dest = args[j + 1]
        if dest is not None:
            for rel, hx in s.get("files", []):
                p = Path(dest) / rel
                if hx is None:
                    p.mkdir(parents=True, exist_ok=True)
                else:
                    p.parent.mkdir(parents=True, exist_ok=True)
                    p.write_bytes(bytes.fromhex(hx))
        return types.SimpleNamespace(returncode=s.get("rc", 0), stdout=s.get("out", ""),
                                     stderr=s.get("err", ""))

    def which(self, cmd, *a, **k):
        return self.spec.get("which", {}).get(cmd)

    def disk_usage(self, p):
        f = self.spec.get("free")
        if isinstance(f, str):
            raise FileNotFoundError(2, "No such file or directory")
        return types.SimpleNamespace(total=0, used=0, free=(1 << 40) if f is None else f)


def py_answer(req: dict):
    op = req["op"]
    sysf = FakeSys(req.get("sys"))
    logged: list = []
    lines: list = []
    backups: list = []

    def cb(s):
        lines.append(s)

    def go():
        d = Path(req["dir"]) if req.get("dir") else Path(".")
        game = d / req.get("game", "") if req.get("game") else d
        at = (lambda k: d / req[k]) if True else None
        if op == "consts":
            return consts()
        if op == "is_presr":
            return osc.is_presr(req.get("build", ""))
        if op == "card_refusal":
            return osc.card_refusal(req.get("build", ""), req.get("sm"))
        if op == "is_package_tag":
            return osc.is_package_tag(req.get("tag"))
        if op == "skipped":
            return osc.skipped(req.get("name", ""))
        if op == "nr_presets":
            return [[k, v] for k, v in osc.nr_presets(req.get("build", ""), req.get("sm")).items()]
        if op == "pick_archive":
            return osc._pick_archive(req.get("assets"), tuple(req.get("skip") or ()),
                                     tuple(req.get("want") or ()))
        if op == "resolve":
            return list(osc.resolve(req.get("build", "")))
        if op == "archive_name":
            return osc.archive_name(req.get("build", ""))
        if op == "archive_cache_name":
            return osc._archive_name(req.get("tag"), req.get("url"))
        if op == "is_optiscaler":
            return osc.is_optiscaler(at("path"))
        if op == "find_existing":
            return [str(p) for p in osc.find_existing(game, req.get("ignore", ""))]
        if op == "find_legacy":
            return [str(p) for p in osc.find_legacy(game)]
        if op == "suggest_proxy":
            return osc.suggest_proxy(game, req.get("avoid") or ())
        if op == "seven_zip":
            r = osc._seven_zip()
            return None if r is None else str(r)
        if op == "seven_zip_real":
            shutil.which = real_which
            r = osc._seven_zip()
            return None if r is None else str(r)
        if op == "which_real":
            return real_which(req.get("cmd", ""))
        if op == "tar_exe":
            return str(osc._tar_exe())
        if op == "extract_7z":
            return osc.extract_7z(at("archive"), at("dest"))
        if op == "unpacked":
            return str(osc._unpacked(at("archive")))
        if op == "top":
            return str(osc._top(game))
        if op == "install":
            rel = req.get("release")

            def bk(p):
                if req.get("backup_raise"):
                    raise RuntimeError("backup refused")
                backups.append(str(p))
            return osc.install(game, req.get("proxy", osc.DEFAULT_PROXY), log=cb,
                               backup=bk if req.get("backup") else None,
                               release=tuple(rel) if rel else None)
        if op == "ini_set":
            return osc._ini_set(req.get("text", ""), req.get("section", ""),
                                dict(req.get("values") or []))
        if op == "ini_get":
            return osc._ini_get(req.get("text", ""), req.get("section", ""), req.get("key", ""))
        if op == "log_values":
            return [[k, v] for k, v in osc._log_values(req.get("text", "")).items()]
        if op == "fmt":
            return osc._fmt(req.get("v"))
        if op == "enable_nr":
            return osc.enable_nr(game, log=cb, settings=req.get("settings_v"))
        if op == "set_overlay_key":
            return osc.set_overlay_key(game, req.get("vk"), log=cb)
        if op == "set_fps_cap":
            return osc.set_fps_cap(game, req.get("cap"), log=cb)
        if op == "enable_mfg_unlock":
            return osc.enable_mfg_unlock(game, log=cb)
        if op == "enable_fg":
            return osc.enable_fg(game, log=cb)
        if op == "set_dx11_bridged_upscaler":
            return osc.set_dx11_bridged_upscaler(game, log=cb)
        if op == "enable_inputs":
            return osc.enable_inputs(game, req.get("upscaler", ""), req.get("api", ""), log=cb)
        if op == "describe_nr":
            return osc.describe_nr(req.get("settings_v"))
        if op == "requirements_note":
            gpu.driver_version = lambda: req.get("driver")
            return osc.requirements_note(req.get("sm"))
        raise AssertionError(f"unknown op {op}")

    real_which = shutil.which
    saved = (log.write, osc.subprocess, shutil.which, shutil.disk_usage, sources.SEVEN_ZR,
             prefs.FILE, gpu.driver_version)
    env_saved = {k: os.environ.get(k) for k in (req.get("env") or {})}

    def wrapped():
        if req.get("settings") is not None:
            p = Path(req["dir"]) / "settings.json"
            p.write_text(req["settings"], encoding="utf-8", newline="")
            prefs.FILE = p
            prefs._good.clear()
        for k, v in (req.get("env") or {}).items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
        log.write = lambda text, level="info": logged.append([level, text])
        osc.subprocess = types.SimpleNamespace(run=sysf.run, CREATE_NO_WINDOW=0x08000000)
        shutil.which = real_which if (req.get("sys") or {}).get("real_which") else sysf.which
        shutil.disk_usage = sysf.disk_usage
        if (req.get("sys") or {}).get("seven_zr"):
            u, w = req["sys"]["seven_zr"]
            sources.SEVEN_ZR = (tuple(u), w)
        return go()

    try:
        out = run(req, wrapped)
    finally:
        (log.write, osc.subprocess, shutil.which, shutil.disk_usage, sources.SEVEN_ZR,
         prefs.FILE, gpu.driver_version) = saved
        prefs._good.clear()
        for k, v in env_saved.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
    out["log"] = logged
    out["cb"] = lines
    out["runs"] = sysf.runs
    out["backups"] = backups
    return out


def consts():
    return {
        "builds": [[k, v] for k, v in osc.BUILDS.items()],
        "forks": [[k, a, list(s)] for k, (a, s) in osc.FORKS.items()],
        "want": [[k, list(w)] for k, w in osc.WANT.items()],
        "proxy_names": list(osc.PROXY_NAMES),
        "proxy_help": [[k, v] for k, v in osc.PROXY_HELP.items()],
        "legacy": list(osc.LEGACY_FILES),
        "skip": sorted(osc.SKIP),
        "skip_suffixes": sorted(osc.SKIP_SUFFIXES, key=[".pdb", ".exp", ".lib"].index),
        "presets": [[k, v] for k, v in osc.NR_PRESETS.items()],
        "styles": [[k, v] for k, v in osc.NR_STYLES.items()],
        "passes": [[k, v] for k, v in osc.NR_PASSES.items()],
        "scale": [osc.NR_SCALE_MIN, osc.NR_SCALE_MAX, osc.NR_SCALE_DEFAULT],
        "fg": [osc.FG_SECTION, [[k, v] for k, v in osc.FG_VALUES.items()],
               [[k, v] for k, v in osc.FG_HUD.items()], list(osc.FG_LIBS)],
        "inputs": [[k, [[a, b] for a, b in v.items()]] for k, v in osc.INPUT_KEYS.items()],
        "misc": [osc.API, osc.LIST_API, osc.OVERLAY_KEY, osc.MAIN_DLL, osc.FORWARDER, osc.INI,
                 osc.BACKUP_SUFFIX, osc.DEFAULT_PROXY, osc.PACKAGE_WORD, osc.NR_SECTION,
                 osc.LOG_SECTION, osc.HOTFIX_SECTION, osc.MFG_SECTION, osc.DX12_UPSCALER,
                 osc.DRIVER_MIN, osc.MFG_SM] + [x for kv in osc.PRESR_BEFORE_SR.items() for x in kv],
        "log_values": [[k, v] for k, v in osc.LOG_VALUES.items()],
        "hotfix": [[k, v] for k, v in osc.HOTFIX_VALUES.items()],
        "mfg": [[k, v] for k, v in osc.MFG_VALUES.items()],
    }


# ----------------------------------------------------------------- fixtures

def asset(repo, tag, n, i=0):
    return {"name": n, "browser_download_url": f"{GH}/{repo}/releases/download/{tag}/{n}", "size": 100 + i}


def rel(repo, tag, names=(), draft=False, published=None, **extra):
    r = {"tag_name": tag, "draft": draft, "assets": [asset(repo, tag, n, i) for i, n in enumerate(names)]}
    if published is not None:
        r["published_at"] = published
    r.update(extra)
    return r


def J(v):
    return _ok(json.dumps(v))


def cache_file(url, text, age=10):
    name = hashlib.sha256(url.encode("utf8")).hexdigest()[:32] + ".json"
    return {"path": "api/" + name, "text": text, "age": age}


def zip_bytes(files: dict) -> bytes:
    b = io.BytesIO()
    with zipfile.ZipFile(b, "w") as z:
        for n, data in files.items():
            z.writestr(n, data if isinstance(data, bytes) else data.encode())
    return b.getvalue()


MARK = "OptiScaler.dll".encode("utf-16-le")
BIG_OPTI = (b"MZ" + b"\0" * (1 << 20) + MARK).hex()
BIG_PLAIN = (b"MZ" + b"\0" * (1 << 20)).hex()
SMALL_OPTI = (b"MZ" + MARK).hex()

HOSTILE_ASSETS = [None, [], {}, "abc", 5, 0, True, [None], ["x.zip"], [5], [[1]], [{}],
                  {"name": "OptiScaler-a.zip"},
                  [{"name": 5}], [{"name": None}], [{"name": ["OptiScaler.zip"]}],
                  [{"name": "OptiScaler-v1.zip"}],
                  [{"name": "OptiScaler-v1.zip", "browser_download_url": 7}],
                  [{"name": "x.ZIP"}, {"name": "OPTISCALER-y.7Z", "browser_download_url": "u"}],
                  [{"name": "OptiScaler.zip", "browser_download_url": "a"}, "junk"],
                  ["junk", {"name": "OptiScaler.zip", "browser_download_url": "a"}]]

NAMES = [
    ["OptiScaler-NR-v0.8.4.zip", "OptiScaler-NR-v0.8.4-rtx40-mfg.zip"],
    ["OptiScaler-NR-v0.8.4-rtx40-mfg.zip", "OptiScaler-NR-v0.8.4.zip"],
    ["OptiScaler-NR-v0.8.5-RTX40MFG.zip", "OptiScaler-NR-v0.8.5.zip"],
    ["OptiScaler-NR-v1.zip", "OptiScaler-symbols.zip"],
    ["OptiScaler-symbols.zip", "OptiScaler-NR-v1.zip"],
    ["display-filter-v0.2.0-preview.zip"],
    ["display-filter-v0.2.0-preview.zip", "notes.txt", "OptiScaler.pdb"],
    ["OptiScaler-x-rtx40-mfg.zip"],
    ["OptiScaler_v10.0.0-dev-fork-y4my4my4m-v4_20260905.7z",
     "OptiScaler_v10.0.0-dev-fork-y4my4my4m-v4_20260905_with_DLSS.7z"],
    ["OptiScaler_v10_with_DLSS.7z"],
    ["OptiScaler-DLSSNR-F5-0.1.28.zip", "OptiScaler-DLSSNR-F5-test-0.1.28-dxvk-reframework-ab12.zip"],
    ["OptiScaler-DLSSNR-v0.2.0.zip"],
    ["OptiScaler-b.zip", "OptiScaler-a.zip"],
    ["OptiScaler-a.zip", "OptiScaler-a.zip"],
    ["Opti\u015ecaler-\u00fc.zip", "OptiScaler-\u00fc-rtx40-mfg.zip"],
    ["\u0130OptiScaler.zip", "optiscaler.ZIP"],
    ["OptiScaler.7z.part", "OptiScaler.tar.gz", "OptiScaler"],
    ["OptiScaler-NR-v0.8.4.zip", "OptiScaler-NR-v0.8.4-RTX40-MFG.zip", "OptiScaler-NR-v0.8.4-linux.zip"],
    [".zip", "optiscaler.zip"],
    ["optiscaler", "optiscaler.7z", "a.optiscaler.zip"],
]

SKIPS = [(), ("rtx40-mfg",), ("with_dlss",), ("-test-",), ("RTX40",), ("zip",)]
WANTS = [(), ("rtx40-mfg",), ("rtx40-mfg", "linux"), ("nothing",)]


def requests(base: Path, games: list[Path]):
    n = 0

    def d():
        nonlocal n
        n += 1
        return str(base / f"r{n}")

    yield {"op": "consts"}
    yield from pure_requests()
    yield from pick_requests()
    yield from resolve_requests(d)
    yield from file_requests(d)
    yield from seven_requests(d)
    yield from unpacked_requests(d)
    yield from install_requests(d)
    yield from ini_requests(d)
    yield from game_requests(d, games)
    # last, so the numbered folders of fixed/optiscaler.json stay where they are
    yield from room_requests(d)
    yield from edge_requests(d)


def edge_requests(d):
    """The boundaries a mutation slipped through (2026-12-13): a cap of 1
    and 2 frames per second (the "> 0" test), after every numbered folder
    above."""
    for cap in [1, 2]:
        yield {"op": "set_fps_cap", "dir": d(), "setup": ini_files("plain"), "game": "g", "cap": cap}


def room_requests(d):
    """The room checks: the cache's (nothing unpacked yet), the game
    folder's (already unpacked), and a drive that cannot be asked."""
    URL = f"{GH}/Dagherbou/OptiScaler_DLSSNR/releases/download/v0.2.0/OptiScaler-DLSSNR-v0.2.0.zip"
    zhex = zip_bytes({"OptiScaler.dll": b"MZ new opti" * 10, "OptiScaler.ini": b"[DlssNr]\r\n",
                      "SHA256SUMS.txt": b"0 x", "!! EXTRACT ALL FILES TO GAME FOLDER !!": b""}).hex()
    stem = osc._archive_name("v0.2.0", URL)[:-4]
    pre = [{"path": f"cache/unpacked/{stem}/OptiScaler.dll", "text": "MZ cached"},
           {"path": f"cache/unpacked/{stem}/OptiScaler/big.bin", "text": "b" * 300}]
    fresh = [{"path": "g", "dir": True}]
    taken = [{"path": "g/OptiScaler.ini", "text": "x" * 200}]
    for free in [1 << 20, (64 << 20) + 100, (64 << 20) + 400, "err"]:
        for setup in [fresh, fresh + pre, taken + pre]:
            yield {"op": "install", "dir": d(), "setup": setup, "game": "g", "release": ["v0.2.0", URL],
                   "net": {URL: _ok(hx=zhex)}, "sys": {"free": free}}


def pure_requests():
    for name in ["SHA256SUMS.txt", "sha256sums.txt", "!! EXTRACT ALL FILES TO GAME FOLDER !!", "!", " !x",
                 "a.PDB", ".pdb", "x.lib.txt", "setup_windows.bat", "OptiScaler.dll", "", "a!", "\u00fc.Exp"]:
        yield {"op": "skipped", "name": name}
    builds = ["", "y4my4my4m", "wilsjo2", "wilsjo2-mfg", "janblade", "jlrouzies", "WILSJO2", "x", " wilsjo2"]
    for b in builds:
        yield {"op": "is_presr", "build": b}
        # sm as gpu.detect gives it: an int or None
        for sm in [None, 0, 75, 86, 88, 89, 100, 120, 121]:
            yield {"op": "nr_presets", "build": b, "sm": sm}
        for sm in [None, 89, 89.0, 120, 75, "89", True, 0, [89]]:
            yield {"op": "card_refusal", "build": b, "sm": sm}
    for t in [None, "", "  ", "v0.2.0-dlssnr", "V0.8.5", "0.8", "nightly", "NIGHTLY ", "?", " ? ",
              "display-filter-v0.2.0-preview", "v", "vv1", "x1", "\u0663.1", "v\u0663", "\u00b2",
              0, 1, 1.5, True, False, [], ["v1"], {"a": 1}, "\u0130", "  v1  ", "\tnightly\n",
              "v0.8.5\u2028", "\u212a1"]:
        yield {"op": "is_package_tag", "tag": t}
    for tag in ["v1", "nightly", 5, None, 1.0, "?", "a/b", "\u00fc", True, ["x"]]:
        for url in ["https://x/y/OptiScaler-NR-v0.8.4.zip", "https://x/y/pkg.7z", "https://x/y/PKG.7Z",
                    "https://x/y/PKG.ZIP", "pkg", "", "/", "a/b/", "https://x/\u00fc\u00df name+%20.zip",
                    "https://x/" + "a" * 120 + ".zip", "https://x/" + "\u0130" * 90 + ".zip",
                    "https://x/y/.zip", "https://x/y/.7z", "https://x/y/a..b..c.zip",
                    "https://x/y/a b\tc.7z.zip", 5, None, ["u"]]:
            yield {"op": "archive_cache_name", "tag": tag, "url": url}
    for v in [True, False, 0, 1, -3, 0.75, 0.5, 1.0, 2.0, 0.125, 0.005, 0.004, 1e300, 1e-300, -0.5,
              123.456, 0.995, "x", "", None, [1], {"a": 1}, 10 ** 15, 0.1 + 0.2, 2.675, -0.0]:
        yield {"op": "fmt", "v": v}
    sets = [None, {}, [], "", 0, "abc", [1], 5,
            {"WorkingScale": 0.75}, {"WorkingScale": 0.5, "Preset": 2, "Style": 1},
            {"WorkingScale": "0.6"}, {"WorkingScale": " 1e2 "}, {"WorkingScale": "x"},
            {"WorkingScale": [1]}, {"WorkingScale": True}, {"WorkingScale": None},
            {"WorkingScale": 1e200}, {"WorkingScale": 1e307}, {"WorkingScale": "inf"},
            {"WorkingScale": "nan"}, {"WorkingScale": 0.125}, {"WorkingScale": 0.005},
            {"WorkingScale": 0.025}, {"WorkingScale": 2.5}, {"WorkingScale": -0.35},
            {"Preset": 0}, {"Preset": 1}, {"Preset": 3}, {"Preset": 7}, {"Preset": "2"},
            {"Preset": "x"}, {"Preset": 2.9}, {"Preset": True}, {"Preset": [1]}, {"Preset": {"a": 1}},
            {"Preset": 1e300}, {"Preset": " 3 "}, {"Preset": "\u0663"},
            {"Passes": 2}, {"Passes": 3}, {"Passes": 1}, {"Passes": "3"}, {"Passes": "x"},
            {"Passes": 2.7}, {"Passes": "1e400"}, {"Passes": [2]}, {"Passes": 1e20}, {"Passes": True},
            {"Style": 2}, {"Style": 5}, {"Style": "1"}, {"Style": "z"}, {"Style": False},
            {"RunBeforeSR": True}, {"RunBeforeSR": 0}, {"RunBeforeSR": "yes"},
            {"WorkingScale": 0.75, "Preset": 1, "Passes": 2, "Style": 2, "RunBeforeSR": True}]
    for s in sets:
        yield {"op": "describe_nr", "settings_v": s}
    for sm in [None, 75, 86, 89, 119, 120, 121, 120.0, "120", True, [1]]:
        for drv in [None, "", "616.56", "616.55", "616.6", "621.40", "500", "abc", "616.56.1", " 616.56"]:
            yield {"op": "requirements_note", "sm": sm, "driver": drv}


def pick_requests():
    for names in NAMES:
        assets = [asset("o/r", "v1", nm, i) for i, nm in enumerate(names)]
        for skip in SKIPS:
            for want in WANTS:
                yield {"op": "pick_archive", "assets": assets, "skip": list(skip), "want": list(want)}
    for a in HOSTILE_ASSETS:
        for skip in [(), ("rtx40-mfg",)]:
            for want in [(), ("rtx40-mfg",)]:
                yield {"op": "pick_archive", "assets": a, "skip": list(skip), "want": list(want)}


def resolve_requests(d):
    builds = ["", "y4my4my4m", "wilsjo2", "wilsjo2-mfg", "janblade", "jlrouzies", "nope"]
    api = {b: (osc.FORKS[b][0] if b in osc.FORKS else osc.API) for b in builds}
    shapes = {
        "normal": [rel("o/r", "v0.8.5", ["OptiScaler-NR-v0.8.5.zip", "OptiScaler-NR-v0.8.5-rtx40-mfg.zip"],
                       published="2026-09-20T00:00:00Z"),
                   rel("o/r", "v0.8.4", ["OptiScaler-NR-v0.8.4.zip"], published="2026-09-10T00:00:00Z")],
        "filter_first": [rel("o/r", "display-filter-v0.2.0-preview", ["display-filter-v0.2.0-preview.zip"],
                             published="2026-09-21T00:00:00Z"),
                         rel("o/r", "v0.8.5", ["OptiScaler-NR-v0.8.5.zip"], published="2026-09-20T00:00:00Z")],
        "draft_nightly": [rel("o/r", "v9", ["OptiScaler-NR-v9.zip"], draft=True, published="2026-12-01"),
                          rel("o/r", "nightly", ["OptiScaler_nightly.7z"], published="2026-11-30"),
                          rel("o/r", "v1", ["OptiScaler_v1.7z", "OptiScaler_v1_with_DLSS.7z"],
                              published="2026-01-01")],
        "same_time": [rel("o/r", "a", ["OptiScaler-a.zip"]), rel("o/r", "b", ["OptiScaler-b.zip"])],
        "no_mfg": [rel("o/r", "v0.8.2", ["OptiScaler-NR-v0.8.2.zip"], published="2026-08-01")],
        "nothing": [rel("o/r", "x", ["notes.txt"]), rel("o/r", "y", [])],
        "mixed_pub": [rel("o/r", "a", ["OptiScaler-a.zip"], published=5),
                      rel("o/r", "b", ["OptiScaler-b.zip"], published="2026")],
        "null_pub": [rel("o/r", "a", ["OptiScaler-a.zip"], published=None),
                     rel("o/r", "b", ["OptiScaler-b.zip"], published="")],
        "bad_elem": [5, rel("o/r", "a", ["OptiScaler-a.zip"])],
        "no_url": [{"tag_name": "v1", "assets": [{"name": "OptiScaler-v1.zip"}]}],
        "no_tag": [{"assets": [asset("o/r", "t", "OptiScaler-t.zip")]}],
        "dict": rel("o/r", "v0.2.0-dlssnr", ["OptiScaler-DLSSNR-v0.2.0.zip"]),
        "dict_filter": rel("o/r", "display-filter-v0.2.0-preview", ["display-filter-v0.2.0-preview.zip"]),
        "dict_none": rel("o/r", "v0.3", []),
        "str": "abc",
        "num": 5,
        "null": None,
        "empty_list": [],
    }
    for b in builds:
        for name, body in shapes.items():
            yield {"op": "resolve", "build": b, "dir": d(), "net": {api[b]: J(body)}}
            yield {"op": "archive_name", "build": b, "dir": d(),
                   "setup": [cache_file(api[b], json.dumps(body))]}
        yield {"op": "archive_name", "build": b, "dir": d()}
        yield {"op": "archive_name", "build": b, "dir": d(), "setup": [cache_file(api[b], "{bad")]}
        yield {"op": "archive_name", "build": b, "dir": d(),
               "setup": [{"path": "api/" + hashlib.sha256(api[b].encode()).hexdigest()[:32] + ".json",
                          "hex": "ff fe 00".replace(" ", "")}]}
        yield {"op": "resolve", "build": b, "dir": d()}       # nothing reachable
    # the default build: /latest without a package, then the list
    older = [rel("o/r", "display-filter-v0.2.0-preview", ["display-filter-v0.2.0-preview.zip"],
                 published="2026-09-21"),
             rel("o/r", "v0.2.0-dlssnr", ["OptiScaler-DLSSNR-v0.2.0.zip"], published="2026-09-01"),
             rel("o/r", "v0.1.9", ["OptiScaler-DLSSNR-v0.1.9.zip"], draft=True, published="2026-09-05")]
    latest = rel("o/r", "display-filter-v0.2.0-preview", ["display-filter-v0.2.0-preview.zip"])
    for lst in [J(older), J([]), J({"a": 1}), J([5, older[1]]), _x(E("HTTPError", "Service Unavailable", code=503)),
                J([rel("o/r", "x", ["y.zip"])]), J([older[0]]),
                J([dict(older[1], published_at=5), dict(older[0], published_at="x")])]:
        yield {"op": "resolve", "build": "", "dir": d(), "net": {osc.API: J(latest), osc.LIST_API: lst}}
    yield {"op": "resolve", "build": "", "dir": d(), "net": {osc.API: J(older)}}
    yield {"op": "resolve", "build": "", "dir": d(), "net": {osc.API: J(5)}}


def file_requests(d):
    shapes = {
        "empty": [],
        "opti_winmm": [{"path": "g/winmm.dll", "hex": BIG_OPTI}],
        "opti_dxgi": [{"path": "g/dxgi.dll", "hex": BIG_OPTI}],
        "plain_dxgi": [{"path": "g/dxgi.dll", "hex": BIG_PLAIN}],
        "small": [{"path": "g/dxgi.dll", "hex": SMALL_OPTI}, {"path": "g/version.dll", "hex": BIG_PLAIN}],
        "dir_named": [{"path": "g/dxgi.dll", "dir": True}, {"path": "g/winmm.dll", "dir": True}],
        "all_taken": [{"path": f"g/{p}", "text": "x"} for p in osc.PROXY_NAMES],
        "legacy": [{"path": f"g/{p}", "text": "x"} for p in osc.LEGACY_FILES]
                  + [{"path": "g/NVNGX.DLL", "text": "y"}],
        "legacy_dir": [{"path": "g/nvapi64.dll", "dir": True}],
        "two": [{"path": "g/dxgi.dll", "hex": BIG_OPTI}, {"path": "g/d3d12.dll", "hex": BIG_OPTI},
                {"path": "g/winmm.dll", "text": "x"}],
    }
    for name, files in shapes.items():
        for ign in ["", "dxgi.dll", "DXGI.DLL", "winmm.dll", "nope"]:
            yield {"op": "find_existing", "dir": d(), "setup": files, "game": "g", "ignore": ign}
        yield {"op": "find_legacy", "dir": d(), "setup": files, "game": "g"}
        for avoid in [[], ["dxgi.dll"], ["DXGI.dll", "winmm.dll"], [5, None], list(osc.PROXY_NAMES)]:
            yield {"op": "suggest_proxy", "dir": d(), "setup": files, "game": "g", "avoid": avoid}
    for hx in [BIG_OPTI, BIG_PLAIN, SMALL_OPTI, ""]:
        yield {"op": "is_optiscaler", "dir": d(), "setup": [{"path": "x.dll", "hex": hx}], "path": "x.dll"}
    yield {"op": "is_optiscaler", "dir": d(), "path": "missing.dll"}
    yield {"op": "is_optiscaler", "dir": d(), "setup": [{"path": "x.dll", "dir": True}], "path": "x.dll"}
    yield {"op": "find_existing", "dir": d(), "game": "nope"}
    yield {"op": "find_legacy", "dir": d(), "game": "nope"}
    for tops in [[], [{"path": "g/a", "dir": True}], [{"path": "g/a.txt", "text": "x"}],
                 [{"path": "g/a", "dir": True}, {"path": "g/b", "dir": True}]]:
        yield {"op": "top", "dir": d(), "setup": tops, "game": "g"}


SZ = b"7z\xbc\xaf\x27\x1c" + b"\0" * 40
EXE = b"MZ" + b"7zr" * 30
EXE_SHA = hashlib.sha256(EXE).hexdigest()
ZR = "https://zr.example/7zr.exe"
PKG = {"OptiScaler.dll": "aa" * 8, "OptiScaler.ini": "5b4c6f675d0d0a".lower(), "x/y.txt": "79"}


def seven_requests(d):
    real_root = os.environ.get("SystemRoot", r"C:\Windows")
    sz_file = {"path": "bin/7z.exe", "text": "MZ"}
    arc = {"path": "a.7z", "hex": SZ.hex()}
    files = [[k, v] for k, v in PKG.items()]

    def q(sys, env=None, extra=(), net=None, archive="a.7z", dest="out", **kw):
        r = {"op": "extract_7z", "dir": d(), "setup": [arc, sz_file, *extra], "archive": archive,
             "dest": dest, "sys": sys}
        if env:
            r["env"] = env
        if net:
            r["net"] = net
        r.update(kw)
        return r

    def which7(dirv):
        return {"7z": str(Path(dirv) / "bin" / "7z.exe")}

    # 7-Zip found by which: works / fails / full / raises
    for runs in [[{"rc": 0, "files": files}],
                 [{"rc": 2, "err": "ERROR: Data Error : x"}, {"rc": 0, "files": files}],
                 [{"rc": 2, "out": "  some output  " + "y" * 400}, {"rc": 1, "err": "tar: LZMA codec is unsupported"}],
                 [{"rc": 2, "err": "There is not enough space on the disk"}],
                 [{"rc": 0, "err": "No space left on device"}],
                 [{"exc": {"cls": "FileNotFoundError", "msg": "The system cannot find the file specified",
                           "errno": 2, "winerror": 2}}],
                 [{"rc": 1, "err": ""}, {"rc": 1, "out": "Unsupported"}],
                 [{"rc": 1, "err": "x"}, {"rc": 1, "err": "No space left on device"}]]:
        for free in [None, 1 << 20, "err"]:
            dd = d()
            r = {"op": "extract_7z", "dir": dd, "setup": [arc, sz_file], "archive": "a.7z", "dest": "out",
                 "sys": {"which": {"7z": str(Path(dd) / "bin" / "7z.exe")}, "runs": runs, "free": free}}
            yield r
    # which names something that is not a file, 7za / 7zr names
    for w in [{"7z": "C:/nope/7z.exe"}, {"7za": "bin/7z.exe"}, {"7z": ""}, {"7zr": "bin"}]:
        yield q({"which": w, "runs": [{"rc": 0}]})
    # no 7-Zip, no tar: the pinned 7zr.exe
    no_tar = {"SystemRoot": None}
    for env_root in ["noroot", ""]:
        for pin in [EXE_SHA, "0" * 64]:
            for net in [{ZR: _ok(hx=EXE.hex())}, {ZR: _x(E("URLError", reason="down"))},
                        {ZR: _ok(body="<html>")}]:
                for runs in [[{"rc": 0, "files": files}], [{"rc": 2, "err": "No space left on device"}],
                             [{"rc": 7, "err": "bad"}],
                             [{"exc": {"cls": "PermissionError", "msg": "Access is denied", "errno": 13,
                                       "winerror": 5}}]]:
                    dd = d()
                    yield {"op": "extract_7z", "dir": dd, "setup": [arc], "archive": "a.7z", "dest": "out",
                           "env": {"SystemRoot": str(Path(dd) / env_root) if env_root else ""},
                           "net": net, "sys": {"runs": runs, "seven_zr": [[ZR], pin]}}
    # tar.exe present (the real one, never run): ok / fails then 7zr / LZMA hint
    for runs in [[{"rc": 0, "files": files}], [{"rc": 1, "err": "tar.exe: Error opening archive: LZMA codec is unsupported"}],
                 [{"rc": 1, "err": "Unrecognized archive format"}, {"rc": 0}],
                 [{"rc": 1, "err": "x"}, {"rc": 2}],
                 [{"rc": 1, "out": "Not enough space on the disk"}]]:
        for net in [{}, {ZR: _ok(hx=EXE.hex())}]:
            yield {"op": "extract_7z", "dir": d(), "setup": [arc], "archive": "a.7z", "dest": "o/u/t",
                   "env": {"SystemRoot": real_root}, "net": net,
                   "sys": {"runs": runs, "seven_zr": [[ZR, ZR + "2"], EXE_SHA]}}
    # a fake SystemRoot that HAS a tar.exe
    for runs in [[{"rc": 0}], [{"rc": 3, "err": "unsupported"}]]:
        dd = d()
        yield {"op": "extract_7z", "dir": dd, "setup": [arc, {"path": "W/System32/tar.exe", "text": "MZ"}],
               "archive": "a.7z", "dest": "out", "env": {"SystemRoot": str(Path(dd) / "W")},
               "sys": {"runs": runs}}
    # dest is a file
    yield {"op": "extract_7z", "dir": d(), "setup": [arc, {"path": "out", "text": "f"}], "archive": "a.7z",
           "dest": "out", "sys": {"runs": [{"rc": 0}]}}
    for env in [{"SystemRoot": r"C:\Windows"}, {"SystemRoot": "C:/Windows/"}, {"SystemRoot": ""},
                {"SystemRoot": None}, {"SystemRoot": "relative\\x"}]:
        yield {"op": "tar_exe", "env": env}
    yield {"op": "seven_zip", "sys": {}}
    yield {"op": "seven_zip_real"}
    for cmd in ["7z", "7za", "7zr", "tar", "tar.exe", "cmd", "python", "notepad.exe", "C:/Windows/System32/tar.exe",
                "nope", "System32/tar.exe"]:
        yield {"op": "which_real", "cmd": cmd}
    for env in [{"PATHEXT": ""}, {"PATHEXT": ".EXE."}, {"PATH": ""}, {"PATHEXT": ".X;;.EXE"}]:
        yield {"op": "which_real", "cmd": "tar", "env": env}


def unpacked_requests(d):
    opti = {"OptiScaler.dll": b"MZ opti", "OptiScaler.ini": b"[DlssNr]\r\nEnabled=false\r\n",
            "OptiScaler/amd_fidelityfx_loader_dx12.dll": b"MZ"}
    wrapped = {f"OptiScaler-NR-v1/{k}": v for k, v in opti.items()}
    evil = {"../evil.dll": b"MZ", "ok.txt": b"x"}
    for name, files in [("OptiScaler-a.zip", opti), ("OptiScaler-w.zip", wrapped), ("OptiScaler-e.zip", evil),
                        ("Opti.ZIP", opti), ("empty.zip", {})]:
        yield {"op": "unpacked", "dir": d(), "archive": f"c/{name}",
               "setup": [{"path": f"c/{name}", "hex": zip_bytes(files).hex()}]}
    yield {"op": "unpacked", "dir": d(), "archive": "c/bad.zip", "setup": [{"path": "c/bad.zip", "text": "PK"}]}
    yield {"op": "unpacked", "dir": d(), "archive": "c/none.zip"}
    # already unpacked: served from the cache, the archive never read
    yield {"op": "unpacked", "dir": d(), "archive": "c/OptiScaler-a.zip",
           "setup": [{"path": "cache/unpacked/OptiScaler-a/only/OptiScaler.dll", "text": "cached"}]}
    yield {"op": "unpacked", "dir": d(), "archive": "c/OptiScaler-a.zip",
           "setup": [{"path": "cache/unpacked/OptiScaler-a", "dir": True},
                     {"path": "cache/unpacked/OptiScaler-a.part/stale.txt", "text": "s"},
                     {"path": "c/OptiScaler-a.zip", "hex": zip_bytes(opti).hex()}]}
    yield {"op": "unpacked", "dir": d(), "archive": "c/OptiScaler-a.zip",
           "setup": [{"path": "cache/unpacked/OptiScaler-a", "text": "a file"},
                     {"path": "c/OptiScaler-a.zip", "hex": zip_bytes(opti).hex()}]}
    for runs in [[{"rc": 0, "files": [["OptiScaler.dll", "4d5a"], ["sub/a.txt", "61"]]}],
                 [{"rc": 0, "files": [["OptiScaler-v1/OptiScaler.dll", "4d5a"]]}],
                 [{"rc": 0}], [{"rc": 5, "err": "broken"}]]:
        yield {"op": "unpacked", "dir": d(), "archive": "c/OptiScaler_v1.7z",
               "setup": [{"path": "c/OptiScaler_v1.7z", "hex": SZ.hex()}],
               "env": {"SystemRoot": os.environ.get("SystemRoot", r"C:\Windows")}, "sys": {"runs": runs}}


def install_requests(d):
    URL = f"{GH}/Dagherbou/OptiScaler_DLSSNR/releases/download/v0.2.0/OptiScaler-DLSSNR-v0.2.0.zip"
    pkg = {"OptiScaler.dll": b"MZ new opti" * 10, "OptiScaler.ini": b"[DlssNr]\r\nEnabled=false\r\n",
           "nvngx.dll_dlssnr.dll": b"MZ fwd", "OptiScaler/amd_fidelityfx_loader_dx12.dll": b"MZ a",
           "OptiScaler/amd_fidelityfx_framegeneration_dx12.dll": b"MZ b",
           "OptiScaler.pdb": b"pdb", "setup_windows.bat": b"bat", "setup_linux.sh": b"sh",
           "SHA256SUMS.txt": b"0 x", "!! EXTRACT ALL FILES TO GAME FOLDER !!": b"",
           "D3D12_Optiscaler/D3D12Core.dll": b"MZ c", "Licenses/LICENSE.txt": b"GPL", "x.LIB": b"lib",
           "sub/OptiScaler.dll": b"MZ deep"}
    wrapped = {f"OptiScaler-v1/{k}": v for k, v in pkg.items()}
    nodll = {"display_filter.exe": b"MZ", "runtime.dll": b"MZ", "README.md": b"r", "CHANGES.md": b"c",
             "a.md": b"a", "b.md": b"b", "c.md": b"c", "zz.EXE": b"MZ"}
    deep_only = {"sub/OptiScaler.dll": b"MZ", "optiscaler.dll.txt": b"x"}
    lower = {"optiscaler.dll": b"MZ"}
    games = {
        "fresh": [{"path": "g", "dir": True}],
        "taken": [{"path": "g/dxgi.dll", "hex": BIG_PLAIN}, {"path": "g/OptiScaler.ini", "text": "[Menu]\r\nX=1\r\n"},
                  {"path": "g/winmm.dll", "hex": BIG_OPTI}, {"path": "g/nvngx.dll", "text": "old"},
                  {"path": "g/OptiScaler.asi", "text": "asi"}],
        "has_backup": [{"path": "g/OptiScaler.ini", "text": "mine"},
                       {"path": "g/OptiScaler.ini.dlss5-autopilot-backup", "text": "older"}],
        "locked": [{"path": "g/winmm.dll", "hex": BIG_OPTI, "attrs": 1},
                   {"path": "g/nvapi64.dll", "text": "x", "attrs": 1}],
        "ro_target": [{"path": "g/OptiScaler.ini", "text": "ro", "attrs": 1}],
        "hidden_target": [{"path": "g/nvngx.dll_dlssnr.dll", "text": "h", "attrs": 2}],
        "dir_target": [{"path": "g/OptiScaler.ini", "dir": True}],
        "file_as_dir": [{"path": "g/OptiScaler", "text": "a file where a folder goes"}],
    }
    for pname, body in [("pkg", pkg), ("wrapped", wrapped), ("nodll", nodll), ("deep", deep_only),
                        ("lower", lower), ("empty", {})]:
        zhex = zip_bytes(body).hex()
        for gname, files in games.items():
            for proxy in ["dxgi.dll", "winmm.dll"]:
                for backup in [False, True]:
                    if pname != "pkg" and (gname not in ("fresh", "taken") or proxy != "dxgi.dll"):
                        continue
                    yield {"op": "install", "dir": d(), "setup": files, "game": "g", "proxy": proxy,
                           "backup": backup, "release": ["v0.2.0", URL], "net": {URL: _ok(hx=zhex)}}
    zhex = zip_bytes(pkg).hex()
    yield {"op": "install", "dir": d(), "setup": games["taken"], "game": "g", "backup": True,
           "backup_raise": True, "release": ["v0.2.0", URL], "net": {URL: _ok(hx=zhex)}}
    for proxy in ["DXGI.dll", "opengl32.dll", ""]:
        yield {"op": "install", "dir": d(), "game": "g", "proxy": proxy, "release": ["v1", URL]}

    for release in [[5, URL], ["v1", 5], [None, URL], ["\u00fc", URL]]:
        yield {"op": "install", "dir": d(), "setup": games["fresh"], "game": "g", "release": release,
               "net": {URL: _ok(hx=zhex)}}
    # no release given: resolve() through the fake API
    latest = {"tag_name": "v0.2.0", "assets": [{"name": "OptiScaler-DLSSNR-v0.2.0.zip",
                                                "browser_download_url": URL, "size": 5}]}
    yield {"op": "install", "dir": d(), "setup": games["fresh"], "game": "g",
           "net": {osc.API: J(latest), URL: _ok(hx=zhex)}}
    yield {"op": "install", "dir": d(), "setup": games["fresh"], "game": "g", "net": {osc.API: J([])}}
    # a download that is not a zip
    yield {"op": "install", "dir": d(), "setup": games["fresh"], "game": "g", "release": ["v1", URL],
           "net": {URL: _ok(body="<html>")}}
    # a .7z release through the fake 7-Zip
    U7 = f"{GH}/y/r/releases/download/v4/OptiScaler_v4.7z"
    yield {"op": "install", "dir": d(), "setup": games["taken"], "game": "g", "release": ["v4", U7],
           "net": {U7: _ok(hx=SZ.hex())}, "env": {"SystemRoot": os.environ.get("SystemRoot", r"C:\Windows")},
           "sys": {"runs": [{"rc": 0, "files": [["OptiScaler_v4/OptiScaler.dll", "4d5a"],
                                                ["OptiScaler_v4/OptiScaler.ini", "5b615d"],
                                                ["OptiScaler_v4/OptiScaler.pdb", "00"]]}]}}


INIS = {
    "none": None,
    "empty": "",
    "plain": "[DlssNr]\nEnabled=false\nWorkingScale=1.0\n",
    "crlf": "[DlssNr]\r\nEnabled=false\r\n\r\n[Log]\r\nLogToFile=false\r\nLogLevel=4\r\n",
    "lone_cr": "[DlssNr]\rEnabled=false\r[Menu]\rShortcutKey=auto\r",
    "bom": "\ufeff[DlssNr]\nEnabled=false\n",
    "caps": "; tuned\n[DLSSNR]\nenabled = false\nworkingscale=0.5\n\n\n[Hotfix]\nCheckForUpdate=true\n",
    "two_sections": "[DlssNr]\nEnabled=false\n[Other]\nA=1\n[DlssNr]\nPreset=3\n",
    "adjacent": "[DlssNr]\n[DlssNr]\nEnabled=0\n",
    "comments": "[Log]\n;LogToFile=true\n# LogLevel=1\nLogLevel = auto \nLogToFile = TRUE\n",
    "log_level0": "[Log]\nLogLevel=0\n",
    "no_newline": "[Upscalers]\nDx11Upscaler=auto",
    "trailing_blank": "[Inputs]\nEnableFsr2Inputs=false\n\n\n\n",
    "ff_vt": "[Menu]\x0cShortcutKey=0x2D\x0b[Other]\x1cB=2\x85C=3\u2028D=4\n",
    "spaces": "  [ dlssnr ]  \n x = 1 \n   [DlssNr]   \n=nokey\nnoeq\n",
    "unicode": "[\u00dcml]\n\u015fey=1\n[DlssNr]\nEnabled=\u0130\n",
    "brackets": "[]\n[[x]]\n[DlssNr\nEnabled=1\n]\n",
    "only_blank": "\n\n\n",
    "text_tail": "garbage line\n",
}
INI_HEX = {
    "utf16": ("\ufeff[DlssNr]\r\nEnabled=false\r\n".encode("utf-16-le")).hex(),
    "latin1": "[DlssNr]\nName=\xe9\xff\n".encode("latin-1").hex(),
    "nul": b"[Log]\nLogToFile=\0true\n".hex(),
    "truncated_utf8": b"[Menu]\nK=\xc3".hex(),
}


def ini_files(kind):
    if kind in INI_HEX:
        return [{"path": "g/OptiScaler.ini", "hex": INI_HEX[kind]}]
    t = INIS[kind]
    if t is None:
        return [{"path": "g", "dir": True}]
    return [{"path": "g/OptiScaler.ini", "hex": t.encode("utf-8").hex()}]


def ini_requests(d):
    texts = list(INIS.values())[1:]
    secs = ["DlssNr", "dlssnr", "Log", "Menu", "New", "", "Other", "\u00dcml", "[x]"]
    vals = [[["Enabled", "true"]], [["enabled", "1"], ["WorkingScale", "0.75"]],
            [["LogToFile", "true"], ["LogLevel", "2"]], [], [["A", "9"], ["a", "8"]], [["X", "a\rb"]]]
    for t in texts:
        for s in secs:
            for v in vals:
                yield {"op": "ini_set", "text": t, "section": s, "values": v}
            for k in ["Enabled", "enabled", "LogToFile", "LogLevel", "x", "A", "", "ShortcutKey", "\u015fey"]:
                yield {"op": "ini_get", "text": t, "section": s, "key": k}
        yield {"op": "log_values", "text": t}

    kinds = list(INIS) + list(INI_HEX)
    nr_settings = [None, {}, {"WorkingScale": 0.75}, {"WorkingScale": 0.5, "Preset": 2, "Passes": 1,
                                                       "RunBeforeSR": True, "Style": 0},
                   {"Enabled": False}, {"Name": "a\nb"}, {"F": 1.5, "G": 2.0, "H": None, "L": [1, "x"]},
                   [1], "abc", 0]
    for kind in kinds:
        files = ini_files(kind)
        for s in nr_settings:
            yield {"op": "enable_nr", "dir": d(), "setup": files, "game": "g", "settings_v": s}
        for vk in [0, None, 0x2D, 0x24, 7, "45", "x", 300, -45, True, 2.9, [1]]:
            yield {"op": "set_overlay_key", "dir": d(), "setup": files, "game": "g", "vk": vk}
        for cap in [0, 60, 1000, -5, 144]:
            yield {"op": "set_fps_cap", "dir": d(), "setup": files, "game": "g", "cap": cap}
        yield {"op": "enable_mfg_unlock", "dir": d(), "setup": files, "game": "g"}
        yield {"op": "set_dx11_bridged_upscaler", "dir": d(), "setup": files, "game": "g"}
        libs = [{"path": "g/" + n, "text": "MZ"} for n in osc.FG_LIBS]
        yield {"op": "enable_fg", "dir": d(), "setup": files + libs, "game": "g"}
        yield {"op": "enable_fg", "dir": d(), "setup": files + libs[:1], "game": "g"}
        for up in ["fsr", "xess", "dlss", ""]:
            for api in ["DX12", "DX11", "", "dx11"]:
                yield {"op": "enable_inputs", "dir": d(), "setup": files, "game": "g", "upscaler": up, "api": api}
    # read-only, hidden and folder-shaped OptiScaler.ini: nothing can be written
    for attrs in [1, 2, 4, 3]:
        f = [{"path": "g/OptiScaler.ini", "text": "[DlssNr]\nEnabled=false\n", "attrs": attrs},
             *[{"path": "g/" + n, "text": "MZ"} for n in osc.FG_LIBS]]
        for op in ["enable_nr", "set_overlay_key", "enable_mfg_unlock", "enable_fg",
                   "set_dx11_bridged_upscaler", "enable_inputs", "set_fps_cap"]:
            yield {"op": op, "dir": d(), "setup": f, "game": "g", "vk": 0x2D, "upscaler": "fsr", "api": "DX12",
                   "cap": 60}
    f = [{"path": "g/OptiScaler.ini", "dir": True}]
    for op in ["enable_nr", "set_overlay_key", "enable_mfg_unlock", "set_dx11_bridged_upscaler", "enable_inputs",
               "set_fps_cap"]:
        yield {"op": op, "dir": d(), "setup": f, "game": "g", "vk": "x", "upscaler": "xess", "api": "DX11", "cap": 30}
    yield {"op": "enable_nr", "dir": d(), "game": "missing/folder"}
    # the overlay key's name comes out of settings.json (reshade_ini)
    for s in ['{"overlay_key": 36}', '{"overlay_key": 45}', '{"overlay_key": 0}', '{"overlay_key": 7}',
              '{"overlay_key": "x"}', '{"overlay_key": 1e400}', '{bad', '[1]', '{"overlay_key": 114}']:
        yield {"op": "enable_nr", "dir": d(), "setup": ini_files("plain"), "game": "g", "settings": s}


def game_requests(d, games):
    for g in games:
        yield {"op": "find_existing", "dir": d(), "game": str(g), "ignore": "dxgi.dll"}
        yield {"op": "find_legacy", "dir": d(), "game": str(g)}
        yield {"op": "suggest_proxy", "dir": d(), "game": str(g), "avoid": []}



# --- fix round (PORTING.md "Fixed in the port") ---------------------------
# The Python twin of the port's optiscaler fixes, patched into core/ for
# one question at a time; what else moved (another module's fix seen
# through this one) is a recorded proof in rustdiff/fixed/optiscaler.json.
import contextlib  # noqa: E402

_BREAKS = "\n\r\x0b\x0c\x1c\x1d\x1e\x85\u2028\u2029"


def _ini_set_fx(text, section, values):
    lines = text.splitlines()
    vals = [(k, "".join(" " if c in _BREAKS else c for c in str(v))) for k, v in values.items()]
    spans = []
    for i, line in enumerate(lines):
        st = line.strip()
        if st.startswith("[") and st.endswith("]"):
            if spans and spans[-1][1] is None:
                spans[-1][1] = i
            if st[1:-1].lower() == section.lower():
                spans.append([i, None])
    if not spans:
        if lines and lines[-1].strip():
            lines.append("")
        lines.append(f"[{section}]")
        lines += [f"{k}={v}" for k, v in vals]
        return "\n".join(lines) + "\n"
    for sp in spans:
        if sp[1] is None:
            sp[1] = len(lines)
    seen = [False] * len(vals)
    for start, end in spans:
        for i in range(start + 1, end):
            st = lines[i].strip()
            if not st or st[0] in ";#" or "=" not in st:
                continue
            k = st.split("=", 1)[0].strip().lower()
            j = next((j for j, (w, _) in enumerate(vals) if w.lower() == k), None)
            if j is not None:
                lines[i] = f"{vals[j][0]}={vals[j][1]}"
                seen[j] = True
    start, end = spans[0]
    at = end
    while at > start + 1 and not lines[at - 1].strip():
        at -= 1
    for j, (k, v) in enumerate(vals):
        if not seen[j]:
            lines.insert(at, f"{k}={v}")
            at += 1
    return "\n".join(lines) + "\n"


def _int_or_none(v):
    try:
        return int(v)
    except (TypeError, ValueError, OverflowError):
        return None


@contextlib.contextmanager
def _patched():
    old = osc._ini_set, osc.describe_nr, osc.set_overlay_key, osc._unpacked
    o_desc, o_key, o_unp = old[1], old[2], old[3]

    def describe_nr(settings):
        if not settings or not isinstance(settings, dict):
            return o_desc(settings)
        st = dict(settings)
        ws = st.get("WorkingScale")
        ws_line = None
        if ws is not None:
            st.pop("WorkingScale")
            try:
                f = float(ws)
                if abs(f * f * 100.0) != float("inf") and f == f:
                    ws_line = (f"model resolution {int(round(f * 100))}% - about "
                               f"{int(round(100 * f ** 2))}% of the full-size cost; "
                               f"the frame itself stays full detail")
            except (TypeError, ValueError, OverflowError):
                pass
        for k, table in (("Preset", osc.NR_PRESETS), ("Style", osc.NR_STYLES)):
            v = st.get(k)
            if v and _int_or_none(v) is None:
                st[k] = _Raw(v)
        out = o_desc(st)
        return ([ws_line] if ws_line else []) + out

    def set_overlay_key(exe_dir, vk, log=None):
        if vk:
            i = _int_or_none(vk)
            if i is None or not 1 <= i <= 254:
                return None
        return o_key(exe_dir, vk, log)

    def _unpacked(archive):
        out = osc.net.cache_dir() / "unpacked" / Path(archive).stem
        for q in (out, out.with_name(out.name + ".part")):
            if q.is_file():
                q.unlink()
        return o_unp(archive)
    osc._ini_set, osc.describe_nr, osc.set_overlay_key, osc._unpacked = (
        _ini_set_fx, describe_nr, set_overlay_key, _unpacked)
    try:
        yield
    finally:
        osc._ini_set, osc.describe_nr, osc.set_overlay_key, osc._unpacked = old


class _Raw:
    """A Preset/Style value int() cannot read: printed as it is."""
    def __init__(self, v):
        self.v = v

    def __bool__(self):
        return bool(self.v)

    def __int__(self):
        return -10 ** 9          # in no table, so .get() returns the value

    def __str__(self):
        return str(self.v)

    __format__ = lambda self, spec: format(str(self.v), spec)  # noqa: E731


_IDS = {"ini_set": "optiscaler-ini-dup", "enable_nr": "optiscaler-ini-dup", "describe_nr": "optiscaler-describe",
        "set_overlay_key": "optiscaler-key", "unpacked": "optiscaler-unpacked"}


def py_fixed(req):
    op = req.get("op")
    if op not in _IDS:
        return None
    r = dict(req)
    if r.get("dir"):
        r["dir"] = req["dir"] + "_fx"       # its own copy of the setup
    with _patched():
        ans = py_answer(r)
    if r.get("dir"):
        from . import _walk
        d0, d1 = req["dir"], r["dir"]
        e0, e1 = d0.replace("\\", "\\\\"), d1.replace("\\", "\\\\")
        ans = _walk(ans, lambda x: x.replace(e1, e0).replace(d1, d0))
    fid = _IDS[op]
    if op in ("ini_set", "enable_nr") and any(c in json.dumps(req)[:0] or c in str(req) for c in ("\\n", "\\r")):
        fid = "optiscaler-newline"
    return {"id": fid, "ans": ans}


def FIXED(base):
    from . import load_fixed
    return load_fixed("optiscaler", base)
