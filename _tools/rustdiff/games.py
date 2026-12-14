r"""core/games.py against the port: the store readers on hand-made data and
the live scan on this machine.

The store readers are fed worlds built in the scratch folder: a Steam root
with libraryfolders.vdf and appmanifests (escapes, unicode digits, garbage,
manifests Steam is still downloading), Epic manifests (BOMs, UTF-16, wrong
types), Heroic records, Xbox / Amazon / itch / plain-folder trees, and
registry keys for Steam, GOG, EA, Ubisoft, Battle.net and Rockstar - read
under HKCU\Software\dlss5-rustdiff-test-games, since the scanners name
HKLM. The fixed drive paths (C:\XboxGames, D:\Games, ...) move under the
world too. A request names what it moves: "env", "reg", "drives", "prefs".

The live half asks list_games, scan_all, quick_scan, enrich, manual and the
per-folder answers about every game on this machine, read-only; the
settings file is the real one, read and never written.
"""
from __future__ import annotations

import contextlib
import json
import os
import pathlib
import shutil
import subprocess
import sys
import winreg
from pathlib import Path

from core import emulators, games, log, prefs

from . import make_pe, touch
from .prefs import listing, set_attrs

REG_BASE = r"Software\dlss5-rustdiff-test-games"
HKLM, HKCU = winreg.HKEY_LOCAL_MACHINE, winreg.HKEY_CURRENT_USER


# ------------------------------------------------------------ the world

def mark(v):
    """A lone surrogate is printed as <U+DCxx> on both sides."""
    if isinstance(v, str):
        if any(0xD800 <= ord(c) <= 0xDFFF for c in v):
            return "".join(f"<U+{ord(c):04X}>" if 0xD800 <= ord(c) <= 0xDFFF else c for c in v)
        return v
    if isinstance(v, list | tuple):
        return [mark(x) for x in v]
    if isinstance(v, dict):
        return {mark(str(k)): mark(x) for k, x in v.items()}
    return v


_DRIVE_LITERALS = set()
for _d in "CDEFGHIJ":
    _DRIVE_LITERALS |= {f"{_d}:/", f"{_d}:/Program Files/ModifiableWindowsApps",
                        f"{_d}:/XboxGames", f"{_d}:/Amazon Games/Library"}
_DRIVE_LITERALS |= {r"C:\Program Files\EA Games", r"C:\Program Files (x86)\EA Games",
                    r"C:\Program Files (x86)\Steam", r"C:\Program Files\Steam"}


class _FakePath:
    """games.Path / emulators.Path with the fixed drive literals moved."""
    home = staticmethod(pathlib.Path.home)

    def __init__(self, base: str):
        self.base = base

    def __call__(self, *a):
        if len(a) == 1 and isinstance(a[0], str) and a[0] in _DRIVE_LITERALS:
            s = str(pathlib.Path(a[0]))
            rest = s[2:].lstrip("\\")
            root = pathlib.Path(self.base) / s[0]
            return root / rest if rest else root
        return pathlib.Path(*a)


_real_open = winreg.OpenKey


@contextlib.contextmanager
def world(req: dict):
    """Move what the request says, capture the log, put it all back."""
    saved_env = {}
    for k, v in (req.get("env") or {}).items():
        saved_env[k] = os.environ.get(k)
        if v is None:
            os.environ.pop(k, None)
        else:
            os.environ[k] = v
    reg = req.get("reg")
    if reg:
        def fake_open(key, sub, *a, **kw):
            if type(key) is int and key in (HKLM, HKCU):
                tag = "HKLM" if key == HKLM else "HKCU"
                return _real_open(HKCU, f"{reg}\\{tag}\\{sub}", *a, **kw)
            return _real_open(key, sub, *a, **kw)
        winreg.OpenKey = fake_open
    cwd = os.getcwd()
    if req.get("cwd"):
        os.chdir(req["cwd"])
    drives = req.get("drives")
    if drives:
        games.Path = emulators.Path = _FakePath(drives)
    saved_file = prefs.FILE
    if req.get("prefs"):
        prefs.FILE = Path(req["prefs"])
    prefs._good.clear()
    lines, prog = [], []
    w, x = log.write, log.exception

    def cap_write(text, level="info"):
        lines.append([level, str(text)])

    def cap_exc(where, exc=None):
        exc = exc if exc is not None else sys.exc_info()[1]
        lines.append(["ERROR", f"{where}\n{type(exc).__name__}"])

    log.write, log.exception = cap_write, cap_exc
    try:
        yield lines, prog.append
    finally:
        log.write, log.exception = w, x
        prefs.FILE = saved_file
        prefs._good.clear()
        games.Path = emulators.Path = pathlib.Path
        winreg.OpenKey = _real_open
        os.chdir(cwd)
        for k, v in saved_env.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v


def log_out(lines):
    # how long a game took is the clock's answer; pe's own walk cap is
    # written by dlss5-core straight to the log, not through this port
    return [[l, mark(t)] for l, t in lines
            if not t.startswith(("inspected ", "stopped looking for executables under"))]


def run(req: dict, fn):
    """The answer shape both probes use."""
    with world(req) as (lines, progress):
        try:
            r = fn(progress)
        except Exception as e:      # an uncaught exception is an answer too
            return {"err": type(e).__name__}
        return {"ok": {"r": r, "log": log_out(lines), "progress": [mark(p) for p in prog_of(progress)]}}


def prog_of(append):
    return append.__self__


@contextlib.contextmanager
def side(req: dict):
    """A question that writes runs in <dir>\\py; "{side}" is that folder."""
    root = Path(req["dir"]) / "py"
    shutil.rmtree(root, ignore_errors=True)
    root.mkdir(parents=True, exist_ok=True)
    esc = json.dumps(str(root))[1:-1]
    req = json.loads(json.dumps(req).replace("{side}", esc))
    for rel, hx in req.get("files") or []:
        p = root / rel
        if rel.endswith("/"):
            p.mkdir(parents=True, exist_ok=True)
            continue
        touch(p, hx[5:].encode("utf-8") if hx.startswith("TEXT:") else bytes.fromhex(hx))
    for rel, ro, hidden in req.get("attrs") or []:
        set_attrs(root / rel, ro, hidden)
    box = {}
    yield req, box
    out = {"a": box["a"], "files": listing(root)}
    shutil.rmtree(root, ignore_errors=True)
    text = json.dumps(out).replace(str(root).encode().hex(), "{side}".encode().hex())
    # a path inside an error's text is repr()'d: its backslashes doubled
    text = text.replace(json.dumps(str(root).replace("\\", "\\\\"))[1:-1], "{side}")
    box["out"] = json.loads(text.replace(esc, "{side}"))


def side_answer(req: dict, answer):
    box = None
    with side(req) as (r, box):
        box["a"] = answer(r)
    return box["out"]


# ---------------------------------------------------------- Game <-> JSON

def game_of(v: dict) -> games.Game:
    name = v.get("name", "x")
    if isinstance(name, dict) and "bytes" in name:
        name = bytes.fromhex(name["bytes"])
    src = v.get("source")
    g = games.Game(name=name, folder=Path(v["folder"] if isinstance(v.get("folder"), str) else ""),
                   source=src if isinstance(src, str) else "Manual")
    g.exe = Path(v["exe"]) if isinstance(v.get("exe"), str) else None
    g.install_root = Path(v["install_root"]) if isinstance(v.get("install_root"), str) else None
    g.candidates = [Path(c) for c in (v.get("candidates") or []) if isinstance(c, str)]
    g.emu = next((p for p in emulators.PROFILES if p.key == v.get("emu")), None)
    for k in ("bitness", "api", "api_why", "api_detected", "error", "exe_warning", "kind"):
        if k in v:
            setattr(g, k, v[k])
    return g


def name_json(n):
    if isinstance(n, str):
        return mark(n)
    return {"py": type(n).__name__, "str": mark(str(n))}


def opt(p):
    return mark(str(p)) if p is not None else None


def game_json(g) -> dict:
    return {
        "name": name_json(g.name), "folder": mark(str(g.folder)), "exe": opt(g.exe),
        "bitness": mark(g.bitness), "api": mark(g.api), "api_why": mark(g.api_why),
        "api_detected": mark(g.api_detected), "source": mark(g.source),
        "candidates": [mark(str(c)) for c in g.candidates], "error": mark(g.error),
        "emu": g.emu.key if g.emu is not None else None, "install_root": opt(g.install_root),
        "kind": mark(g.kind), "exe_warning": mark(g.exe_warning),
    }


def gl(v):
    return [game_json(g) for g in v]


# ------------------------------------------------------------- answers

SCANS = {"steam": "scan_steam", "epic": "scan_epic", "gog": "scan_gog", "ea": "scan_ea",
         "ubisoft": "scan_ubisoft", "battlenet": "scan_battlenet", "rockstar": "scan_rockstar",
         "amazon": "scan_amazon", "itch": "scan_itch", "heroic": "scan_heroic",
         "xbox": "scan_xbox", "folders": "scan_folders"}


def _call(req: dict, progress):
    op = req["op"]
    p = lambda: Path(req.get("path", ""))
    if op == "steam_root":
        r = games._steam_root()
        return mark(str(r)) if r is not None else None
    if op == "steam_libraries":
        return [mark(str(x)) for x in games._steam_libraries(p())]
    if op == "steam_at":
        saved = games._steam_root
        games._steam_root = lambda: p()
        try:
            return gl(games.scan_steam())
        finally:
            games._steam_root = saved
    if op == "scan":
        if req["which"] == "emulators":
            return gl(games.scan_emulators(progress))
        return gl(getattr(games, SCANS[req["which"]])())
    if op == "list_games":
        return gl(games.list_games(progress, emulators=req.get("emulators", True)))
    if op == "scan_all":
        return gl(games.scan_all(progress))
    if op == "quick_scan":
        a, b = games.quick_scan([game_of(k) for k in req.get("known") or []], progress)
        return [gl(a), gl(b)]
    if op == "enrich":
        return game_json(games.enrich(game_of(req["game"]), chosen=req.get("chosen", False)))
    if op == "manual":
        return game_json(games.manual(Path(req.get("path", ""))))
    if op == "adopt":
        g = game_of(req["game"])
        games.adopt_previous_install(g)
        return game_json(g)
    if op == "installed":
        g = game_of(req["game"])
        try:
            inst = bool(g.installed)
        except Exception as e:
            inst = {"err": type(e).__name__}
        return [mark(str(g.install_dir)), inst, mark(g.bit_label)]
    if op == "same_exe_once":
        return gl(games.same_exe_once([game_of(k) for k in req.get("games") or []]))
    if op == "sort":
        v = [game_of(k) for k in req.get("games") or []]
        v.sort(key=lambda g: g.name.lower())
        return gl(v)
    if op == "has_exe":
        return games._has_exe(p(), req.get("limit", 400))
    if op == "marked":
        return games._marked(p())
    if op == "recorded_exe":
        return mark(games._recorded_exe(p()))
    if op == "display_name":
        return mark(games.display_name(p()))
    if op == "locked":
        return games.is_locked_store_path(p())
    if op == "relative_to":
        return mark(str(p().relative_to(req["other"])))
    if op == "removable":
        return bool(games.is_removable(p()))
    if op == "api_override":
        return mark(games.api_override(p()))
    if op == "bitness_override":
        return games.bitness_override(p())
    if op in ("set_api_override", "set_bitness_override"):
        try:
            getattr(games, op)(p(), req.get("value"))
            r = "ok"
        except Exception as e:
            r = type(e).__name__
        try:
            after = prefs.FILE.read_bytes().hex()
        except OSError:
            after = ""
        return [r, after]
    if op == "emu_api":
        g = game_of(req["game"]) if req.get("game") is not None else None
        a, w = games.emu_api(g, req.get("api"), req.get("why"))
        return [mark(a), mark(w)]
    if op == "constants":
        return {"markers": list(games.MARKER_FILES), "xbox": games.XBOX_HINT,
                "xbox_exe": games.XBOX_EXE_HINT, "protected": games.EXE_PROTECTED_HINT,
                "chosen": games.XBOX_EXE_CHOSEN, "apis": list(games.APIS),
                "not_games": sorted(games.XBOX_NOT_GAMES), "generic": sorted(games.GENERIC_DIRS)}
    raise KeyError(op)


def py_answer(req: dict):
    if req.get("dir"):
        return side_answer(req, lambda r: run(r, lambda progress: _call(r, progress)))
    return run(req, lambda progress: _call(req, progress))


# ------------------------------------------------------------ registry

def reg_wipe(key: str = REG_BASE) -> None:
    try:
        with _real_open(HKCU, key) as k:
            subs = []
            i = 0
            while True:
                try:
                    subs.append(winreg.EnumKey(k, i))
                except OSError:
                    break
                i += 1
        for s in subs:
            reg_wipe(f"{key}\\{s}")
        winreg.DeleteKey(HKCU, key)
    except OSError:
        pass


def reg_put(world_: str, hive: str, path: str, values: dict) -> None:
    """values: name -> str | int (DWORD) | list (MULTI_SZ) | bytes | ("expand", s)."""
    full = f"{REG_BASE}\\{world_}\\{hive}\\{path}"
    with winreg.CreateKeyEx(HKCU, full, 0, winreg.KEY_ALL_ACCESS) as k:
        for n, v in values.items():
            if isinstance(v, tuple):
                winreg.SetValueEx(k, n, 0, winreg.REG_EXPAND_SZ, v[1])
            elif isinstance(v, bool) or v is None:
                winreg.SetValueEx(k, n, 0, winreg.REG_NONE, None)
            elif isinstance(v, int):
                winreg.SetValueEx(k, n, 0, winreg.REG_DWORD, v)
            elif isinstance(v, list):
                winreg.SetValueEx(k, n, 0, winreg.REG_MULTI_SZ, v)
            elif isinstance(v, bytes):
                winreg.SetValueEx(k, n, 0, winreg.REG_BINARY, v)
            else:
                winreg.SetValueEx(k, n, 0, winreg.REG_SZ, v)


def icacls(p: Path, *args) -> None:
    subprocess.run(["icacls", str(p), *args], capture_output=True)


# ------------------------------------------------------------- fixtures

def vdf(paths) -> str:
    body = "".join(f'\t"{i}"\n\t{{\n\t\t"path"\t\t"{p}"\n\t}}\n' for i, p in enumerate(paths))
    return '"libraryfolders"\n{\n' + body + "}\n"


def acf(name=None, installdir=None, flags=None, extra="") -> str:
    out = '"AppState"\n{\n'
    if name is not None:
        out += f'\t"name"\t\t"{name}"\n'
    if installdir is not None:
        out += f'\t"installdir"\t\t"{installdir}"\n'
    if flags is not None:
        out += f'\t"StateFlags"\t\t"{flags}"\n'
    return out + extra + "}\n"


def build_world(base: Path, w: str, hostile: str = "") -> dict:
    """One world: folders, env and registry. Returns the request fields."""
    root = base / w
    env = {"PROGRAMDATA": str(root / "pd"), "LOCALAPPDATA": str(root / "la"),
           "APPDATA": str(root / "ad"), "USERPROFILE": str(root / "home"),
           "ProgramFiles": str(root / "pf"), "ProgramFiles(x86)": str(root / "pf86"),
           "HOMEDRIVE": None, "HOMEPATH": None}
    drives = root / "drives"
    for d in ("pd", "la", "ad", "home", "pf", "pf86"):
        (root / d).mkdir(parents=True, exist_ok=True)
    reg = f"{REG_BASE}\\{w}"

    # Steam
    steam = root / "steam"
    lib2 = root / "lib2"
    uni = root / "lib\u00f6\u4e2d"
    apps = steam / "steamapps"
    common = apps / "common"
    common.mkdir(parents=True, exist_ok=True)
    (lib2 / "steamapps" / "common").mkdir(parents=True, exist_ok=True)
    (uni / "steamapps" / "common" / "Uni").mkdir(parents=True, exist_ok=True)
    make_pe(uni / "steamapps" / "common" / "Uni" / "uni.exe")
    esc = lambda p: str(p).replace("\\", "\\\\")
    touch(apps / "libraryfolders.vdf", vdf([esc(steam), esc(lib2), esc(root / "missing"),
                                             str(lib2).upper().replace("\\", "\\\\"), esc(uni),
                                             str(lib2)]))
    touch(apps / "appmanifest_1.acf", acf("Game A \u00e9", "GameA", 4))
    touch(apps / "appmanifest_2.acf", acf("Game B", "GameB", 1042))
    touch(apps / "appmanifest_3.acf", acf("Game F", "gamef"))
    touch(apps / "appmanifest_4.acf", acf(None, "GameG", 6))
    touch(apps / "appmanifest_5.acf", b'"AppState"\n{\n\t"name"\t"Bad \xff\xfe name"\n\t"installdir"\t"GameH"\n}\n')
    touch(apps / "appmanifest_6.acf", acf("Game I", "GameI", "\u0661\u0660\u0664\u0666"))
    touch(apps / "APPMANIFEST_7.ACF", acf("Game J", "GameJ", "  4"))
    touch(apps / "appmanifest_8.acf", acf("Game K", "GameK", 5) + acf("Second", "Other", 0))
    (apps / "appmanifest_9.acf").mkdir(exist_ok=True)
    touch(apps / "appmanifest_10.acf", '"name" "Spaced\u3000"\n"installdir"\u00a0\u2003"GameL"\n"StateFlags"\x1c"4"\n')
    if hostile == "flags":
        touch(apps / "appmanifest_11.acf", acf("Huge", "GameA", "4" * 5000))
    for n in ("GameA", "GameB", "gameF", "GameG", "GameH", "GameI", "GameJ", "GameK", "GameL"):
        (common / n).mkdir(exist_ok=True)
    make_pe(common / "GameA" / "a.exe")
    make_pe(common / "GameC" / "c.EXE")
    (common / "GameD").mkdir(exist_ok=True)
    touch(common / "GameD" / "dlss5-autopilot.json", "{}")
    (common / "GameE").mkdir(exist_ok=True)
    (common / "GameE" / "sub.exe").mkdir(exist_ok=True)
    touch(common / "readme.txt", "x")
    reg_put(w, "HKCU", r"Software\Valve\Steam", {"SteamPath": str(steam).replace("\\", "/")})

    # Steam's guesses (the registry has nothing usable in world b)
    make_pe(drives / "C" / "Program Files (x86)" / "Steam" / "steamapps" / "common" / "Guessed" / "g.exe")

    # Epic
    man = root / "pd" / "Epic" / "EpicGamesLauncher" / "Data" / "Manifests"
    man.mkdir(parents=True, exist_ok=True)
    ep = root / "epic"
    make_pe(ep / "Ghost" / "GWT.exe")
    make_pe(ep / "Ghost" / "Snowfall" / "Binaries" / "Win64" / "GWT.exe", imports=["d3d11.dll"])
    (ep / "Plain").mkdir(parents=True, exist_ok=True)
    (ep / "Numbered").mkdir(parents=True, exist_ok=True)
    items = {
        "a.item": {"DisplayName": "Ghostwire", "InstallLocation": str(ep / "Ghost"), "LaunchExecutable": "GWT.exe"},
        "b.item": {"DisplayName": "", "InstallLocation": str(ep / "Plain"), "LaunchExecutable": "nope.exe",
                   "bIsApplication": True},
        "c.ITEM": {"DisplayName": 12 if hostile == "names" else "", "InstallLocation": str(ep / "Numbered")},
        "d.item": {"DisplayName": "Plugin", "InstallLocation": str(ep / "Plain"), "bIsApplication": False},
        "e.item": {"DisplayName": "Content", "InstallLocation": str(ep / "Plain"), "bIsExecutable": False},
        "f.item": {"DisplayName": "Gone", "InstallLocation": str(ep / "gone")},
        "g.item": {"DisplayName": "NoLoc"},
        "h.item": {"DisplayName": ["a", 1] if hostile == "names" else "H", "InstallLocation": str(ep / "Plain"),
                   "bIsApplication": 0},
        "i.item": {"DisplayName": "Zero", "InstallLocation": 0},
        "j.item": {"DisplayName": "Abs", "InstallLocation": str(ep / "Plain"),
                   "LaunchExecutable": str(ep / "Ghost" / "GWT.exe")},
    }
    for n, d in items.items():
        touch(man / n, json.dumps(d))
    touch(man / "bom.item", b"\xef\xbb\xbf" + json.dumps({"InstallLocation": str(ep / "Plain")}).encode())
    touch(man / "u16.item", json.dumps({"InstallLocation": str(ep / "Plain")}).encode("utf-16"))
    touch(man / "trunc.item", '{"DisplayName": "x", "Install')
    touch(man / "empty.item", b"")
    (man / "dir.item").mkdir(exist_ok=True)
    touch(man / "u.item", json.dumps({"DisplayName": "\u00fc\u00f1\u00ee", "InstallLocation": str(ep / "Plain")},
                                     ensure_ascii=True))
    touch(man / "dup.item", '{"DisplayName": "one", "DisplayName": "two", "InstallLocation": %s}'
          % json.dumps(str(ep / "Plain")))
    if hostile == "epic_list":
        touch(man / "zz.item", "[1, 2]")
    if hostile == "epic_loc":
        touch(man / "zz.item", json.dumps({"InstallLocation": 5}))
    if hostile == "epic_launch":
        touch(man / "zz.item", json.dumps({"InstallLocation": str(ep / "Plain"), "LaunchExecutable": ["x"]}))
    if hostile == "epic_deep":
        touch(man / "zz.item", "[" * 5000 + "]" * 5000)
    if hostile == "epic_none":
        touch(man / "zz.item", "null")

    # Epic's new launcher: installations.jsonl (header, then one line per
    # state change; the last line of an installationId wins)
    v2 = root / "eglv2"
    make_pe(v2 / "Manifold" / "ManifoldGarden.exe")
    (v2 / "NoExe").mkdir(parents=True, exist_ok=True)
    (v2 / "Flipped").mkdir(parents=True, exist_ok=True)
    (v2 / "Bom").mkdir(parents=True, exist_ok=True)
    (v2 / "\u00e7\u4e2d").mkdir(parents=True, exist_ok=True)
    (root / "cwd" / "relv2").mkdir(parents=True, exist_ok=True)

    def rec(iid, d, complete=True, **kw):
        return json.dumps(dict({"installationId": iid, "complete": complete, "dir": d}, **kw))
    lines = [
        json.dumps({"version": 1, "writtenAt": "2026-11-14T16:25:27Z", "entries": 0}),
        rec("A1", str(v2 / "Manifold"), False, pendingVersion="1.1", launchExecutable="ManifoldGarden.exe"),
        rec("B2", str(v2 / "NoExe"), launchExecutable="gone.exe"),
        rec("A1", str(v2 / "Manifold"), launchExecutable="ManifoldGarden.exe", version="1.1"),
        rec("C3", str(v2 / "missing"), launchExecutable="x.exe"),
        rec("D4", "relv2", launchExecutable=""),
        json.dumps({"installationId": "E5", "complete": True, "dir": 7}),
        json.dumps({"installationId": 8, "complete": True, "dir": str(v2 / "NoExe")}),
        rec("F6", str(v2 / "Flipped")),
        rec("F6", str(v2 / "Flipped"), False),
        "\ufeff" + rec("G7", str(v2 / "Bom")),
        '{"installationId": "H8", "complete": true, "dir": ',
        "[1, 2]",
        "",
        "   ",
        rec("I9", str(v2 / "\u00e7\u4e2d"), complete=1),
        rec("J10", str(v2 / "\u00e7\u4e2d"), launchExecutable=["x"]),
        rec("K11", str(v2 / "NoExe"), launchExecutable=str(v2 / "Manifold" / "ManifoldGarden.exe")),
    ]
    if hostile == "eglv2_deep":
        lines.append("[" * 5000 + "]" * 5000)
        lines.append("null")
    touch(root / "la" / "com.epicgames.eglv2" / "installations.jsonl",
          ("\r\n".join(lines) + "\n").encode("utf8") + b"\xff\xfe junk\n")

    # GOG / EA / Ubisoft / Battle.net / Rockstar
    store = root / "store"
    for n in ("Gog1", "Gog2", "Ea1", "Ubi1", "Bnet1", "Rock1", "Gog\u00f6"):
        (store / n).mkdir(parents=True, exist_ok=True)
    gog = r"SOFTWARE\WOW6432Node\GOG.com\Games"
    reg_put(w, "HKLM", gog + r"\1", {"path": str(store / "Gog1"), "gameName": "Gog One"})
    nm = hostile == "names"
    reg_put(w, "HKLM", gog + r"\2", {"path": str(store / "Gog2"), "gameName": 7 if nm else "Gog Two"})
    reg_put(w, "HKLM", gog + r"\3", {"path": str(store / "missing"), "gameName": "Gone"})
    reg_put(w, "HKLM", gog + r"\4", {"path": str(store / "Gog1")})
    reg_put(w, "HKLM", gog + r"\5", {"gameName": "NoPath"})
    reg_put(w, "HKLM", r"SOFTWARE\GOG.com\Games\6", {"path": ("expand", str(store / "Gog\u00f6")),
                                                      "gameName": ["multi", "name"] if nm else ("expand", "Ex")})
    if nm:
        reg_put(w, "HKLM", r"SOFTWARE\GOG.com\Games\7", {"path": str(store / "Gog2"), "gameName": b"\x01bin"})
        reg_put(w, "HKLM", r"SOFTWARE\GOG.com\Games\8", {"path": str(store / "Gog2"), "gameName": None})
    if hostile == "gog_type":
        reg_put(w, "HKLM", r"SOFTWARE\GOG.com\Games\9", {"path": 5, "gameName": "x"})
    ea = r"SOFTWARE\WOW6432Node\Electronic Arts"
    reg_put(w, "HKLM", ea + r"\Battlefield", {"Install Dir": str(store / "Ea1") + "\\"})
    reg_put(w, "HKLM", ea + r"\Gone", {"Install Dir": str(store / "nope")})
    reg_put(w, "HKLM", ea + r"\NoValue", {"Other": "x"})
    reg_put(w, "HKLM", r"SOFTWARE\Electronic Arts\Dot", {"Install Dir": ""})
    if hostile == "ea_type":
        reg_put(w, "HKLM", r"SOFTWARE\Electronic Arts\Bad", {"Install Dir": ["a"]})
    for n in ("Dead Space", "Mass Effect"):
        (drives / "C" / "Program Files" / "EA Games" / n).mkdir(parents=True, exist_ok=True)
    touch(drives / "C" / "Program Files" / "EA Games" / "file.txt", "x")
    (drives / "C" / "Program Files (x86)" / "EA Games" / "Old").mkdir(parents=True, exist_ok=True)
    ubi = r"SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs"
    reg_put(w, "HKLM", ubi + r"\635", {"InstallDir": str(store / "Ubi1").replace("\\", "/") + "/"})
    reg_put(w, "HKLM", ubi + r"\636", {"InstallDir": 1})  if hostile == "ubi_type" else None
    un = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"
    reg_put(w, "HKLM", un + r"\Battle.net", {"InstallLocation": str(store / "Bnet1"), "DisplayName": "Battle.net"})
    reg_put(w, "HKLM", un + r"\Overwatch BATTLE.NET", {"InstallLocation": str(store / "Bnet1"), "DisplayName": 3 if nm else "Overwatch"})
    reg_put(w, "HKLM", un + r"\NotOne", {"InstallLocation": str(store / "Bnet1"), "DisplayName": "Other"})
    reg_put(w, "HKCU", un + r"\Diablo Battle.net", {"InstallLocation": str(store / "Bnet1")})
    reg_put(w, "HKCU", un + r"\Hearth Battle.net", {"InstallLocation": str(store / "Gog\u00f6"),
                                                    "DisplayName": "Hearth"})
    if hostile == "bnet_type":
        reg_put(w, "HKLM", un + r"\Z Battle.net", {"InstallLocation": b"\x00", "DisplayName": "x"})
    rock = r"SOFTWARE\WOW6432Node\Rockstar Games"
    reg_put(w, "HKLM", rock + r"\Grand Theft Auto V", {"InstallFolder": str(store / "Rock1")})
    reg_put(w, "HKLM", rock + r"\Launcher", {"InstallFolder": str(store / "Rock1")})
    reg_put(w, "HKLM", rock + r"\Social Club", {"InstallFolder": str(store / "Rock1")})
    reg_put(w, "HKLM", r"SOFTWARE\Rockstar Games\Rockstar Games Launcher", {"InstallFolder": str(store / "Rock1")})
    reg_put(w, "HKLM", r"SOFTWARE\Rockstar Games\Red Dead", {"InstallFolder": str(store / "nope")})
    if hostile == "rock_type":
        reg_put(w, "HKLM", r"SOFTWARE\Rockstar Games\Bad", {"InstallFolder": 9})
    # Emulators in Add/Remove Programs
    (store / "PCSX2 Install").mkdir(parents=True, exist_ok=True)
    make_pe(store / "PCSX2 Install" / "pcsx2-qt.exe")
    reg_put(w, "HKLM", un + r"\PCSX2", {"DisplayName": "PCSX2 Nightly", "InstallLocation": str(store / "PCSX2 Install")})
    reg_put(w, "HKLM", r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Dol",
            {"DisplayName": 5, "InstallLocation": str(store)})
    reg_put(w, "HKCU", un + r"\RA", {"DisplayName": "RetroArch 1.19", "InstallLocation": ""})
    reg_put(w, "HKCU", un + r"\RB", {"DisplayName": "retroarch x"})
    if hostile == "emu_type":
        reg_put(w, "HKCU", un + r"\RC", {"DisplayName": "Cemu", "InstallLocation": 7})

    # Xbox
    xb = drives / "C" / "XboxGames"
    make_pe(xb / "Forza" / "Content" / "forza.exe")
    make_pe(xb / "Halo" / "halo.exe")
    (xb / "GameSave").mkdir(parents=True, exist_ok=True)
    (xb / "Minecraft Launcher").mkdir(parents=True, exist_ok=True)
    touch(xb / "file.txt", "x")
    make_pe(drives / "D" / "Program Files" / "ModifiableWindowsApps" / "Mod" / "mod.exe")
    # Amazon / itch
    (root / "la" / "Amazon Games" / "Library" / "Am1").mkdir(parents=True, exist_ok=True)
    (drives / "E" / "Amazon Games" / "Library" / "Am2").mkdir(parents=True, exist_ok=True)
    (root / "ad" / "itch" / "apps" / "Itch1").mkdir(parents=True, exist_ok=True)
    touch(root / "ad" / "itch" / "apps" / "note.txt", "x")
    # Heroic
    her = root / "ad" / "heroic"
    hg = root / "heroicgames"
    for n in ("H1", "H2", "H3"):
        (hg / n).mkdir(parents=True, exist_ok=True)
    touch(her / "legendaryConfig" / "legendary" / "installed.json", json.dumps({
        "a": {"install_path": str(hg / "H1"), "title": "Heroic One"},
        "b": {"install_path": "", "path": str(hg / "H2"), "app_name": "h2"},
        "c": "not a dict", "d": {"install_path": str(hg / "nope"), "title": "Gone"},
        "e": {"title": "NoLoc"}, "f": {"install_path": str(hg / "H3"), "title": 0, "app_name": ""}}))
    touch(her / "gog_store" / "installed.json", json.dumps([{"path": str(hg / "H2"), "title": None},
                                                            [1], {"install_path": str(hg / "H3"),
                                                                  "title": {"x": 1}}]))
    touch(her / "nile_config" / "nile" / "installed.json", "{bad json")
    if hostile == "heroic_bytes":
        touch(her / "nile_config" / "nile" / "installed.json", b'{"a": "\xff"}')
    if hostile == "heroic_num":
        touch(her / "nile_config" / "nile" / "installed.json", "5")
    if hostile == "heroic_str":
        touch(her / "nile_config" / "nile" / "installed.json", '"abc"')
    if hostile == "heroic_loc":
        touch(her / "nile_config" / "nile" / "installed.json", json.dumps([{"install_path": 3}]))
    # Plain folders
    for d, n, sub in (("D", "Games", "G1"), ("D", "Games", ".hidden"), ("D", "Games", "$Recycle"),
                      ("D", "Games", "SteamLibrary"), ("D", "Games", "Common"), ("D", "Spiele", "G2"),
                      ("C", "Games", "G3"), ("J", "Giochi", "G4"), ("D", "My Games", "G5")):
        (drives / d / n / sub).mkdir(parents=True, exist_ok=True)
    make_pe(drives / "D" / "Games" / "G1" / "Bin" / "g1.exe", imports=["d3d9.dll"])
    touch(drives / "D" / "Games" / "loose.txt", "x")
    # the same folder through two stores: the store wins
    (drives / "D" / "Games" / "Ea1").mkdir(parents=True, exist_ok=True)

    # Emulators in the search roots
    make_pe(root / "pf" / "PCSX2" / "pcsx2-qt.exe")
    make_pe(root / "pf" / "Dolphin Emulator" / "DOLPHIN.EXE")
    make_pe(root / "pf" / "Emus" / "RetroArch" / "retroarch.exe", imports=["d3d11.dll"])
    make_pe(root / "pf" / "Emus" / "Deep" / "x" / "ppsspp.exe")
    make_pe(root / "pf" / ".hidden" / "duckstation.exe")
    make_pe(root / "home" / "Desktop" / "xenia_canary.exe")
    (root / "home" / "Downloads" / "rpcs3.exe").mkdir(parents=True, exist_ok=True)
    make_pe(drives / "D" / "Emulators" / "Cemu" / "Cemu.exe", imports=["opengl32.dll"])
    make_pe(drives / "E" / "PPSSPP" / "PPSSPPWindows64.exe")
    make_pe(drives / "E" / "Eden" / "eden.exe", imports=["d3d12.dll"])
    make_pe(common / "RetroArch" / "retroarch.exe")
    make_pe(drives / "C" / "Emulators" / "melonDS.exe")
    make_pe(root / "cwd" / "here" / "here.exe")
    return {"env": env, "reg": reg, "drives": str(drives), "cwd": str(root / "cwd")}


def enrich_fixtures(base: Path) -> tuple[list, dict]:
    """Game folders for enrich/adopt/installed, and the settings they use."""
    e = base / "enrich"
    specs = []

    def spec(**kw):
        specs.append(kw)

    # the store's stub and the real exe under Binaries (Ghostwire)
    d = e / "Ghost"
    make_pe(d / "GWT.exe")
    make_pe(d / "Snowfall" / "Binaries" / "Win64" / "GWT.exe", imports=["d3d11.dll"])
    spec(name="Ghost", folder=str(d), exe=str(d / "GWT.exe"), source="Epic")
    spec(name="Ghost", folder=str(d), exe=str(d / "GWT.exe"), source="Epic",
         candidates=[str(d / "Snowfall" / "Binaries" / "Win64" / "GWT.exe")])
    spec(name="Ghost", folder=str(d / "Snowfall"), exe=str(d / "GWT.exe"), source="Epic",
         candidates=[str(d / "Snowfall" / "Binaries" / "Win64" / "GWT.exe")])
    # an earlier install recorded beside another candidate
    for n, rec in (("Rec1", {"exe": "Game.exe"}), ("Rec2", {"exe": "  "}), ("Rec3", {"exe": "Missing.exe"}),
                   ("Rec4", [1]), ("Rec5", None), ("Rec6", {"exe": 5}), ("Rec7", {"exe": " Game.exe\t"})):
        d = e / n
        make_pe(d / "Game.exe", imports=["d3d9.dll"])
        make_pe(d / "Bin" / "Win64" / "Game.exe", imports=["d3d12.dll"])
        make_pe(d / "Bin" / "Win64" / "Other.exe", imports=["d3d11.dll"])
        target = d / "Bin" / "Win64" / "dlss5-autopilot.json"
        if rec is None:
            touch(target, b"\xff{not json")
        else:
            touch(target, json.dumps(rec))
        spec(name=n, folder=str(d), source="Steam")
        spec(name=n, folder=str(d), exe=str(d / "Game.exe"), source="Steam")
        spec(name=n, folder=str(d), exe=str(d / "Game.exe"), source="Steam", chosen=True)
    d = e / "OldRec"
    make_pe(d / "x64" / "game.exe")
    touch(d / "x64" / "dlss5kur-kurulum.json", json.dumps({"exe": "game.exe"}))
    touch(d / "dlss5-installer.json", "{}")
    spec(name="OldRec", folder=str(d))
    # what installed() reads
    for n, files in (("RolledBack", {"dlss5-autopilot.json": json.dumps(
                        {"notes": ["rolled back: nothing of this install was left in the folder"], "files": []})}),
                     ("RolledFiles", {"dlss5-autopilot.json": json.dumps(
                        {"notes": ["rolled back: nothing of this install was left in the folder"],
                         "files": ["dxgi.dll"]})}),
                     ("RolledTurk", {"dlss5-autopilot.json": json.dumps(
                        {"notes": ["rolled back: nothing of this install was left in the folder"],
                         "dosyalar": ["a"]})}),
                     ("RolledNotes", {"dlss5-autopilot.json": json.dumps({"notes": "rolled back"})}),
                     ("RolledBin", {"dlss5-autopilot.json": b"\xff\xfe"}),
                     ("Loose", {"dlss5-feed.addon64": "x"}),
                     ("LooseLoader", {"dlss5-feed.addon64": "x", "dxgi.dll": "x"}),
                     ("LooseIni", {"dlss5-bridge.addon64": "x", "OptiScaler.ini": "x"}),
                     ("Old", {"dlss5kur-kurulum.json": "{}"})):
        d = e / n
        make_pe(d / "game.exe")
        for f, data in files.items():
            touch(d / f, data)
        spec(name=n, folder=str(d))
    # broken PE, nothing to run, an emulator, a manifest whose files is a number
    d = e / "Broken"
    touch(d / "game.exe", b"MZ" + b"\0" * 100)
    spec(name="Broken", folder=str(d))
    spec(name="Broken", folder=str(d), exe=str(d / "game.exe"), chosen=True)
    d = e / "Empty"
    d.mkdir(parents=True, exist_ok=True)
    spec(name="Empty", folder=str(d))
    d = e / "EmptyRec"
    (d / "sub").mkdir(parents=True, exist_ok=True)
    touch(d / "sub" / "dlss5-autopilot.json", json.dumps({"exe": "x.exe"}))
    touch(d / "sub" / "x.exe", b"")
    spec(name="EmptyRec", folder=str(d), candidates=[str(d / "sub" / "x.exe")])
    d = e / "Eden"
    make_pe(d / "eden.exe", imports=["d3d12.dll"])
    spec(name="Manual", folder=str(d), source="Manual")
    spec(name="Store", folder=str(d), source="Steam")
    d = e / "Cemu"
    make_pe(d / "Cemu.exe", imports=["d3d11.dll"])
    spec(name="Manual", folder=str(d), source="Manual")
    d = e / "Duck"
    make_pe(d / "duckstation-qt-x64.exe", imports=["d3d11.dll"])
    spec(name="Duck", folder=str(d), source="Manual", emu="pcsx2")
    d = e / "Files5"
    make_pe(d / "game.exe", imports=["d3d9.dll"])
    touch(d / "dlss5-autopilot.json", json.dumps({"files": 5}))
    touch(d / "nvngx_dlss.dll", b"x")
    spec(name="Files5", folder=str(d))
    d = e / "Forced"
    make_pe(d / "game.exe", imports=["d3d11.dll"])
    spec(name="Forced", folder=str(d))
    d = e / "ForcedEmu"
    make_pe(d / "rpcs3.exe", imports=["d3d12.dll"])
    spec(name="ForcedEmu", folder=str(d))
    d = e / "Weird\u00f6\u4e2d"
    make_pe(d / "w.exe", bits=32, imports=["opengl32.dll"])
    spec(name="Weird", folder=str(d))
    # a protected exe: open() is refused, stat() is not (#157, #897)
    for n in ("XboxGames", "Library"):
        d = e / n / "Prot" / "Content"
        make_pe(d / "prot.exe", imports=["d3d12.dll"])
        spec(name="Prot", folder=str(d), source="Xbox")
        spec(name="Prot", folder=str(d), exe=str(d / "prot.exe"), source="Xbox", chosen=True)
    # exe given but gone; candidates outside the folder
    d = e / "Gone"
    make_pe(d / "real.exe")
    spec(name="Gone", folder=str(d), exe=str(d / "gone.exe"))
    spec(name="Outside", folder=str(d), exe=str(e / "Forced" / "game.exe"),
         candidates=[str(e / "Ghost" / "Snowfall" / "Binaries" / "Win64" / "GWT.exe")])
    prefs_ = {"api_override": {str(e / "Forced").lower(): "DX9", str(e / "ForcedEmu").lower(): "DX12",
                               str(e / "Weird\u00f6\u4e2d").lower(): 5},
              "bitness_override": {str(e / "XboxGames" / "Prot" / "Content").lower(): 32,
                                   str(e / "Library" / "Prot" / "Content").lower(): True}}
    return specs, prefs_


def requests(base: Path, game_folders: list[Path]):
    reg_wipe()
    yield {"op": "constants"}
    # worlds: a has everything, b has a registry Steam cannot use, the rest
    # each break one store
    worlds = {"a": build_world(base, "a")}
    worlds["b"] = build_world(base, "b")
    reg_put("b", "HKCU", r"Software\Valve\Steam", {"SteamPath": 5, "InstallPath": str(base)})
    hostiles = ("names", "flags", "epic_list", "epic_loc", "epic_launch", "epic_deep", "epic_none", "eglv2_deep", "gog_type",
                "ea_type", "ubi_type", "bnet_type", "rock_type", "emu_type", "heroic_bytes", "heroic_num",
                "heroic_str", "heroic_loc")
    for h in hostiles:
        worlds[h] = build_world(base, h, h)
    worlds["c"] = {"env": {"PROGRAMDATA": "", "LOCALAPPDATA": None, "APPDATA": "",
                           "USERPROFILE": str(base / "nohome"), "ProgramFiles": None,
                           "ProgramFiles(x86)": str(base / "nope")},
                   "reg": f"{REG_BASE}\\empty", "drives": str(base / "nodrives"), "cwd": str(base / "a" / "cwd")}
    prefs_file = base / "settings.json"
    specs, pf = enrich_fixtures(base)
    touch(prefs_file, json.dumps(pf))
    for name, wd in worlds.items():
        wd = dict(wd, prefs=str(prefs_file))
        yield {"op": "steam_root", **wd}
        for which in list(SCANS) + ["emulators"]:
            yield {"op": "scan", "which": which, **wd}
        yield {"op": "list_games", **wd}
        yield {"op": "list_games", "emulators": False, **wd}
        yield {"op": "scan_all", **wd}
    wa = dict(worlds["a"], prefs=str(prefs_file))
    root = base / "a"
    yield {"op": "steam_libraries", "path": str(root / "steam"), **wa}
    yield {"op": "steam_libraries", "path": str(root / "nosteam"), **wa}
    yield {"op": "steam_at", "path": str(root / "steam"), **wa}
    yield {"op": "steam_at", "path": str(base / "flags" / "steam"), **wa}
    # quick_scan: what stays, what goes, what is new
    known = [
        {"name": "Hand", "folder": str(base / "enrich" / "Forced"), "source": "Manual"},
        {"name": "Gone", "folder": str(base / "nowhere"), "source": "Manual"},
        {"name": "Emu", "folder": str(root / "pf" / "PCSX2"), "source": "Emulator", "emu": "pcsx2"},
        {"name": "Video", "folder": str(base / "enrich" / "Empty"), "source": "Steam", "kind": "video"},
        {"name": "Left", "folder": str(root / "steam" / "steamapps" / "common" / "GameE"), "source": "Steam"},
        {"name": "Kept", "folder": str(root / "steam" / "steamapps" / "common" / "GameD"), "source": "Steam"},
        {"name": "Listed", "folder": str(root / "steam" / "steamapps" / "common" / "GameA"), "source": "Steam",
         "exe": str(root / "steam" / "steamapps" / "common" / "GameA" / "a.exe")},
        {"name": "Same", "folder": str(base / "enrich" / "LooseLoader"), "source": "Steam",
         "exe": str(base / "enrich" / "LooseLoader" / "game.exe")},
    ]
    yield {"op": "quick_scan", "known": known, **wa}
    yield {"op": "quick_scan", "known": known[:1], **wa}
    yield {"op": "quick_scan", "known": [], **dict(worlds["c"], prefs=str(prefs_file))}
    yield {"op": "quick_scan", "known": [dict(known[0], name=5), dict(known[1], name="b")], **wa}

    # enrich / adopt / installed, with the settings
    prot = [base / "enrich" / n / "Prot" / "Content" / "prot.exe" for n in ("XboxGames", "Library")]
    for p in prot:
        icacls(p, "/deny", "*S-1-1-0:(R)")
    pr = {"prefs": str(prefs_file)}
    try:
        for s in specs:
            chosen = s.pop("chosen", False)
            yield {"op": "enrich", "game": s, "chosen": chosen, **pr}
            yield {"op": "enrich", "game": s, "chosen": not chosen, **pr}
            yield {"op": "adopt", "game": s, **pr}
            yield {"op": "installed", "game": s, **pr}
            yield {"op": "installed", "game": dict(s, install_root=s["folder"], bitness=64), **pr}
        yield {"op": "enrich", "game": {"name": "NoPrefs", "folder": str(base / "enrich" / "Forced")},
               "prefs": str(base / "missing.json")}
        for p in prot:
            yield {"op": "manual", "path": str(p), **pr}
    finally:
        for p in prot:
            icacls(p, "/reset")
    for p in sorted((base / "enrich").iterdir()):
        yield {"op": "manual", "path": str(p), **pr}
        for x in p.rglob("*.exe"):
            yield {"op": "manual", "path": str(x), **pr}
        yield {"op": "marked", "path": str(p)}
        yield {"op": "recorded_exe", "path": str(p)}
        for sub in p.rglob("*"):
            if sub.is_dir():
                yield {"op": "marked", "path": str(sub)}
                yield {"op": "recorded_exe", "path": str(sub)}
    # same_exe_once / sort
    a = base / "enrich" / "LooseLoader"
    yield {"op": "same_exe_once", "games": [
        {"name": "one", "folder": str(a), "exe": str(a / "game.exe"), "source": "Steam"},
        {"name": "two", "folder": str(a), "exe": str(a / "GAME.exe"), "source": "Rockstar"},
        {"name": "emu", "folder": str(a), "exe": str(a / "game.exe"), "emu": "pcsx2"},
        {"name": "vid", "folder": str(a), "exe": str(a / "game.exe"), "kind": "video"},
        {"name": "none", "folder": str(a)},
        {"name": "three", "folder": str(base / "enrich" / "Forced"), "exe": str(a / "game.exe")},
        {"name": "four", "folder": str(base / "enrich" / "Loose"), "exe": str(base / "enrich" / "Loose" / "game.exe")},
        {"name": "five", "folder": str(base / "enrich" / "LooseIni"), "exe": str(base / "enrich" / "Loose" / "game.exe")},
    ], **pr}
    for names in (["b", "A", "c"], ["\u00e9", "e", "E", "Z"], ["x", 5], [5], [{"bytes": "41"}, {"bytes": "61"}],
                  ["a", {"bytes": "41"}], [None], [], ["same", "Same", "SAME"]):
        yield {"op": "sort", "games": [{"name": n, "folder": str(base)} for n in names]}
    # small answers
    yield {"op": "has_exe", "path": str(root / "steam" / "steamapps" / "common" / "GameC")}
    yield {"op": "has_exe", "path": str(root / "steam" / "steamapps" / "common" / "GameE")}
    yield {"op": "has_exe", "path": str(root / "steam" / "steamapps")}
    yield {"op": "has_exe", "path": str(root / "steam" / "steamapps"), "limit": 2}
    yield {"op": "has_exe", "path": str(base / "nope")}
    for pth in ("C:\\XboxGames\\X\\Content", "D:\\Program Files\\WindowsApps\\x", "D:\\Program Files\\ModifiableWindowsApps\\x",
                "D:\\xboxgamesX\\y", "\\\\srv\\XboxGames\\a", "rel\\XBOXGAMES", "", "C:\\"):
        yield {"op": "locked", "path": pth}
    for pth in ("D:\\Games\\World War Z\\bin", "D:\\x\\Binaries\\Win64", "C:\\bin\\win64", "C:\\", "bin",
                "D:\\Games\\Retail\\Shipping\\exe", "\\\\srv\\share\\bin", "D:\\G\u00f6\\x64", ""):
        yield {"op": "display_name", "path": pth}
    for a_, b_ in (("C:\\a\\b\\c", "C:\\a"), ("C:\\a\\b", "c:\\A"), ("C:\\a", "C:\\a"), ("C:\\a\\b", "C:\\x"),
                   ("C:\\a\\b", "D:\\a"), ("a\\b", "a"), ("C:\\a\\b", "C:/a/")):
        yield {"op": "relative_to", "path": a_, "other": b_}
    for d in "CDEFGHIJZ":
        yield {"op": "removable", "path": f"{d}:\\"}
    # overrides: read on hostile settings, written in a side folder
    e = base / "enrich"
    for body in (pf, {"api_override": [1]}, {"api_override": "DX9"}, {"api_override": None},
                 {"api_override": {str(e / "Forced").lower(): {"a": 1}}}, {"bitness_override": 5},
                 {"bitness_override": {str(e / "Forced").lower(): 64.0}},
                 {"bitness_override": {str(e / "Forced").lower(): "64"}},
                 {"bitness_override": {str(e / "Forced").lower(): 64}}, "[" * 4000 + "]" * 4000, "{bad", []):
        f = base / f"prefs-{abs(hash(json.dumps(body))) % 10**8}.json"
        touch(f, body if isinstance(body, str) else json.dumps(body))
        for folder in (e / "Forced", e / "ForcedEmu", e / "Weird\u00f6\u4e2d", e / "XboxGames" / "Prot" / "Content"):
            yield {"op": "api_override", "path": str(folder), "prefs": str(f)}
            yield {"op": "bitness_override", "path": str(folder), "prefs": str(f)}
        for op, values in (("set_api_override", ["DX11", "dx11", "", None, 5, "Vulkan", "OpenGL"]),
                           ("set_bitness_override", [32, 64, None, True, "32", 32.0, 16])):
            for v in values:
                yield {"op": op, "path": "C:\\Games\\X", "value": v, "dir": str(base / "side"),
                       "prefs": "{side}\\settings.json",
                       "files": [["settings.json", (body if isinstance(body, str) else json.dumps(body)).encode().hex()]]}
        yield {"op": "set_api_override", "path": "C:\\Games\\Y", "value": "DX12", "dir": str(base / "side"),
               "prefs": "{side}\\settings.json"}
    for g_, api, why in ((None, "DX12", "x"), ({"emu": "yuzu", "folder": "x"}, "DX12", "imp"),
                         ({"emu": "melonds", "folder": "x"}, "dx11", "imp"), ({"emu": "cemu", "folder": "x"}, "Vulkan", "w"),
                         ({"emu": "pcsx2", "folder": "x"}, "DX11", "w"), ({"folder": "x"}, "DX9", "w"),
                         ({"emu": "mgba", "folder": "x"}, 5, "w"), ({"emu": "rpcs3", "folder": "x"}, "Dx\u0130", None)):
        yield {"op": "emu_api", "game": g_, "api": api, "why": why}

    # ---- this machine, read-only
    yield {"op": "steam_root"}
    for which in list(SCANS) + ["emulators"]:
        yield {"op": "scan", "which": which}
    yield {"op": "list_games"}
    yield {"op": "list_games", "emulators": False}
    yield {"op": "scan_all"}
    with world({}):
        live = games.list_games(emulators=False)
    known = [{"name": g.name, "folder": str(g.folder), "source": g.source} for g in live[::2]]
    known.append({"name": "Hand", "folder": str(base / "enrich" / "Forced"), "source": "Manual"})
    yield {"op": "quick_scan", "known": known}
    for g in live:
        s = {"name": g.name, "folder": str(g.folder), "source": g.source}
        if g.exe:
            s["exe"] = str(g.exe)
        yield {"op": "enrich", "game": s}
        yield {"op": "installed", "game": s}
        yield {"op": "adopt", "game": s}
    for d in game_folders:
        yield {"op": "manual", "path": str(d)}
        yield {"op": "enrich", "game": {"name": "x", "folder": str(d)}}
        yield {"op": "marked", "path": str(d)}
        yield {"op": "recorded_exe", "path": str(d)}
        yield {"op": "has_exe", "path": str(d)}
        yield {"op": "display_name", "path": str(d)}
        with world({}):
            g = games.enrich(games.Game(name="x", folder=d))
        for c in g.candidates[:6]:
            yield {"op": "enrich", "game": {"name": "x", "folder": str(d), "exe": str(c), "source": "Steam"},
                   "chosen": True}
            yield {"op": "enrich", "game": {"name": "x", "folder": str(d), "exe": str(c), "source": "Steam",
                                            "candidates": [str(x) for x in g.candidates]}}
    reg_wipe()


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
# core/games + core/emulators with the port's fixes, applied in the diff
# only. Each piece is the Python form of one FIXED(...) comment in
# rust/crates/games.

_PATH_VALUES = {"path", "Install Dir", "InstallDir", "InstallLocation", "InstallFolder",
                "SteamPath", "InstallPath"}


def _epic_fixed():
    man = games.Path(os.environ.get("PROGRAMDATA", r"C:\ProgramData")) / \
        "Epic" / "EpicGamesLauncher" / "Data" / "Manifests"
    if not man.is_dir():
        return []
    out = []
    for item in man.glob("*.item"):
        try:
            d = json.loads(item.read_text(encoding="utf8", errors="replace"))
        except (OSError, ValueError, RecursionError):          # games-epic
            continue
        if not isinstance(d, dict):                              # games-epic
            continue
        if d.get("bIsApplication") is False or d.get("bIsExecutable") is False:
            continue
        loc = d.get("InstallLocation")
        if not isinstance(loc, str) or not os.path.isabs(loc) or not games.Path(loc).is_dir():   # games-path
            continue
        name = d.get("DisplayName") or games.Path(loc).name
        if not isinstance(name, str):                            # games-name
            name = games.Path(loc).name
        g = games.Game(name=name, folder=games.Path(loc), source="Epic")
        launch = d.get("LaunchExecutable")
        if launch and isinstance(launch, str):                   # games-path
            cand = games.Path(loc) / launch
            if cand.is_file():
                g.exe = cand
        out.append(g)
    return out


def _heroic_fixed():
    out = []
    cfg = games.Path(os.environ.get("APPDATA", "")) / "heroic"
    for rel in ("legendaryConfig/legendary/installed.json",
                "gog_store/installed.json", "nile_config/nile/installed.json"):
        p = cfg / rel
        if not p.is_file():
            continue
        try:
            data = json.loads(p.read_text(encoding="utf8"))
        except (OSError, ValueError, RecursionError):            # games-heroic
            continue
        if isinstance(data, dict):
            items = data.values()
        elif isinstance(data, list):
            items = data
        else:                                                    # games-heroic
            continue
        for it in items:
            if not isinstance(it, dict):
                continue
            loc = it.get("install_path") or it.get("path")
            name = it.get("title") or it.get("app_name") or ""
            if not isinstance(loc, str) or not os.path.isabs(loc):   # games-path
                continue
            if games.Path(loc).is_dir():
                nm = name or games.Path(loc).name
                if not isinstance(nm, str):                      # games-name
                    nm = games.Path(loc).name
                out.append(games.Game(name=nm, folder=games.Path(loc), source="Heroic"))
    return out


def _recorded_exe_fixed(d):
    for name in ("dlss5-autopilot.json", "dlss5kur-kurulum.json", "dlss5-installer.json"):
        f = d / name
        if not f.is_file():
            continue
        try:
            data = json.loads(f.read_text(encoding="utf8", errors="replace"))
        except (OSError, ValueError, RecursionError):            # games-deep
            continue
        if isinstance(data, dict):
            exe = data.get("exe")
            if isinstance(exe, str) and exe.strip():
                return exe.strip()
    return None


def _name_key(g):
    return (g.name if isinstance(g.name, str) else str(g.name)).lower()


class _Sorted(list):
    """same_exe_once's list, sorted the port's way (games-name)."""

    def sort(self, key=None, reverse=False):
        super().sort(key=_name_key, reverse=reverse)


def _text_names(f):
    def run_(*a, **kw):
        out = f(*a, **kw)
        for g in out:                                            # games-name
            if not isinstance(g.name, str):
                g.name = g.folder.name
        return out
    return run_


class _Shutil:
    """emulators' shutil: no backup copied from a config the write will be
    refused on (emulators-readonly)."""

    def __getattr__(self, n):
        return getattr(shutil, n)

    @staticmethod
    def copy2(src, dst, **kw):
        if str(dst).endswith(emulators.BACKUP_SUFFIX):
            import ctypes
            a = ctypes.windll.kernel32.GetFileAttributesW(str(src))
            if a != 0xFFFFFFFF and a & 0x7:
                return dst
        return shutil.copy2(src, dst, **kw)


import re as _re  # noqa: E402


class _Re:
    """games' re: a StateFlags longer than int()'s 4300-digit limit reads
    as its last three digits, which decide bit 2 (1000 is a multiple of 8)."""

    def __getattr__(self, n):
        return getattr(_re, n)

    @staticmethod
    def search(pat, s, *a):
        m = _re.search(pat, s, *a)
        if m and pat.startswith('"StateFlags"') and len(m.group(1)) > 4300:
            return _re.search("(.+)", m.group(1)[-3:])
        return m


@contextlib.contextmanager
def twin():
    saved = {n: getattr(games, n) for n in ("_scan_epic_items", "scan_heroic", "_recorded_exe", "same_exe_once",
                                            "scan_gog", "scan_battlenet")}
    real_q = winreg.QueryValueEx

    def query(k, name):
        v = real_q(k, name)
        if name in _PATH_VALUES and (not isinstance(v[0], str) or not os.path.isabs(v[0])):   # games-path
            raise FileNotFoundError(2, "not a usable path")
        return v
    seo = saved["same_exe_once"]
    games._scan_epic_items, games.scan_heroic = _epic_fixed, _heroic_fixed
    games._recorded_exe = _recorded_exe_fixed
    games.same_exe_once = lambda gs: _Sorted(seo(gs))
    games.scan_gog = _text_names(saved["scan_gog"])
    games.scan_battlenet = _text_names(saved["scan_battlenet"])
    games.re = _Re()                                             # games-flags
    winreg.QueryValueEx = query
    emulators.shutil = _Shutil()
    try:
        yield
    finally:
        for n, f in saved.items():
            setattr(games, n, f)
        games.re = _re
        winreg.QueryValueEx = real_q
        emulators.shutil = shutil


_WORLD_FIX = {"names": "games-name", "flags": "games-flags", "epic_list": "games-epic",
              "epic_deep": "games-epic", "epic_none": "games-epic", "heroic_bytes": "games-heroic",
              "heroic_num": "games-heroic", "heroic_str": "games-heroic", "heroic_loc": "games-path"}


def fix_id(req) -> str:
    op = req.get("op")
    if op in ("sort", "quick_scan", "same_exe_once"):
        return "games-name"
    if op in ("recorded_exe", "enrich", "adopt", "manual", "installed"):
        return "games-deep"
    if op in ("set_backend", "cycle", "restore_backend"):
        return "emulators-readonly"
    pd = (req.get("env") or {}).get("PROGRAMDATA") or ""
    return _WORLD_FIX.get(Path(pd).parent.name, "games-path")


def py_fixed(req):
    with twin():
        if req.get("op") == "sort":
            ans = run(req, lambda progress: gl(sorted([game_of(k) for k in req.get("games") or []],
                                                     key=_name_key)))
        else:
            ans = py_answer(req)
    return {"id": fix_id(req), "ans": ans}


def _swap(a, old: Path, new: Path):
    t = json.dumps(a)
    for o, n in ((old, new),):
        t = t.replace(json.dumps(str(o))[1:-1], json.dumps(str(n))[1:-1])
    return json.loads(t)


def FIXED(base):
    """Proofs on the file system only: requests() wipes the registry before
    these are asked, so the registry stores are proven by py_fixed above."""
    fx = base / "fx"
    out = []

    def epic_world(d: Path, bad: bool):
        man = d / "pd" / "Epic" / "EpicGamesLauncher" / "Data" / "Manifests"
        (d / "G").mkdir(parents=True, exist_ok=True)
        touch(man / "good.item", json.dumps({"DisplayName": "Good", "InstallLocation": str(d / "G")}))
        if bad:
            touch(man / "zz.item", "[1, 2]")
        return {"op": "scan", "which": "epic", "env": {"PROGRAMDATA": str(d / "pd")}}
    bad, good = epic_world(fx / "e1", True), epic_world(fx / "e0", False)
    out.append({"id": "games-epic", "req": bad, "py": {"err": "AttributeError"},
                "rs": _swap(py_answer(good), fx / "e0", fx / "e1")})

    def heroic_world(d: Path, bad: bool):
        her = d / "ad" / "heroic"
        (d / "H").mkdir(parents=True, exist_ok=True)
        touch(her / "legendaryConfig" / "legendary" / "installed.json",
              json.dumps({"a": {"install_path": str(d / "H"), "title": "Heroic One"}}))
        if bad:
            touch(her / "nile_config" / "nile" / "installed.json", b'{"a": "\xff"}')
        return {"op": "scan", "which": "heroic", "env": {"APPDATA": str(d / "ad")}}
    bad, good = heroic_world(fx / "h1", True), heroic_world(fx / "h0", False)
    out.append({"id": "games-heroic", "req": bad, "py": {"err": "UnicodeDecodeError"},
                "rs": _swap(py_answer(good), fx / "h0", fx / "h1")})

    def steam_world(d: Path, flags: str):
        apps = d / "steamapps"
        (apps / "common" / "GameA").mkdir(parents=True, exist_ok=True)
        make_pe(apps / "common" / "GameA" / "a.exe")
        touch(apps / "appmanifest_1.acf", acf("Game A", "GameA", flags))
        return {"op": "steam_at", "path": str(d)}
    bad, good = steam_world(fx / "s1", "4" * 5000), steam_world(fx / "s0", "4")
    out.append({"id": "games-flags", "req": bad, "py": {"err": "ValueError"},
                "rs": _swap(py_answer(good), fx / "s0", fx / "s1")})

    # a relative InstallLocation was read against the current directory
    er = fx / "er"
    (er / "relgame").mkdir(parents=True, exist_ok=True)
    touch(er / "pd" / "Epic" / "EpicGamesLauncher" / "Data" / "Manifests" / "r.item",
          json.dumps({"DisplayName": "Rel", "InstallLocation": "relgame"}))
    q = {"op": "scan", "which": "epic", "env": {"PROGRAMDATA": str(er / "pd")}, "cwd": str(er)}
    a = py_answer(q)
    assert [g["folder"] for g in a["ok"]["r"]] == ["relgame"], a
    out.append({"id": "games-path", "req": q, "py": a, "rs": {"ok": dict(a["ok"], r=[])}})

    r1, r0 = fx / "r1", fx / "r0"
    touch(r1 / "dlss5-autopilot.json", "[" * 5000 + "]" * 5000)
    touch(r1 / "dlss5kur-kurulum.json", json.dumps({"exe": "Game.exe"}))
    touch(r0 / "dlss5kur-kurulum.json", json.dumps({"exe": "Game.exe"}))
    out.append({"id": "games-deep", "req": {"op": "recorded_exe", "path": str(r1)},
                "py": {"err": "RecursionError"},
                "rs": py_answer({"op": "recorded_exe", "path": str(r0)})})

    two = [{"name": "b game", "folder": str(fx / "n1")}, {"name": 5, "folder": str(fx / "n0")}]
    out.append({"id": "games-name", "req": {"op": "sort", "games": two},
                "py": {"err": "AttributeError"},
                "rs": py_answer({"op": "same_exe_once", "games": two[::-1]})})
    # another module's fix seen through enrich (pe-files), recorded
    from . import load_fixed
    return out + load_fixed("games", base)
