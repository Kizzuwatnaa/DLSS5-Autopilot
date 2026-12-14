r"""core/mirror.py against the port: which process is a game (the refusal),
the helper's arguments for every kind of target, the refusal text, whether
a folder is ready, and the constants the window and the CLI print. The
writers (prepare, start) launch or copy a real exe and stay out of the diff.
"""
from __future__ import annotations

import json
from pathlib import Path

from core import mirror


def _answer(req):
    op = req["op"]
    if op == "game_running":
        return mirror.game_running([tuple(p) for p in req["procs"]], req["installs"], req["exclude"])
    if op == "refusal":
        return mirror.refusal(req["name"])
    if op == "target_args":
        try:
            return mirror.target_args(req["target"], [tuple(m) for m in req["monitors"]],
                                      [tuple(w) for w in req["windows"]])
        except mirror.MirrorError as e:
            return {"error": "MirrorError", "msg": str(e)}
    if op == "ready":
        return mirror.ready(Path(req["folder"]))
    if op == "default_dir":
        return str(mirror.default_dir())
    if op == "consts":
        return [mirror.HELPER, mirror.HELPER_LOG, mirror.DIR_NAME, mirror.ROUTE, mirror.RECORD, mirror.HOTKEY,
                mirror.LABEL, mirror.BLURB, mirror.SCREEN_PREFIX, mirror.WINDOW_PREFIX,
                list(mirror.GAME_DIR_MARKS), list(mirror.NOT_GAME_MARKS)]
    raise KeyError(op)


def py_answer(req: dict):
    try:
        return {"ok": _answer(req)}
    except Exception as e:
        return {"err": type(e).__name__}


PROCS = [
    ("game.exe", r"D:\SteamLibrary\steamapps\common\Elden Ring\Game\eldenring.exe"),
    ("EpicGamesLauncher.exe", r"C:\Program Files (x86)\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe"),
    ("eos.exe", r"C:\Program Files (x86)\Epic Games\Epic Online Services\EpicOnlineServices.exe"),
    ("fn.exe", r"C:\Program Files\Epic Games\Fortnite\FortniteGame\Binaries\Win64\fn.exe"),
    ("x.exe", r"C:\XboxGames\Forza\Content\x.exe"),
    ("riot.exe", r"C:\Riot Games\Riot Client\RiotClientServices.exe"),
    ("val.exe", r"C:\Riot Games\VALORANT\live\val.exe"),
    ("mine.exe", r"E:\Games\Mine\bin\mine.exe"),
    ("mirror.exe", r"C:\Users\x\AppData\Local\dlss5-autopilot\mirror\dlss5-mirror.exe"),
    ("mpc-hc64.exe", r"C:\Users\x\Videos\DLSS5 Player\mpc-hc64.exe"),
    ("explorer.exe", r"C:\Windows\explorer.exe"),
    ("noPath.exe", ""),
    ("slash.exe", "d:/steamlibrary/STEAMAPPS/common/g/slash.exe"),
    ("\u0130.exe", "C:\\\u0130STANBUL\\Steamapps\\Common\\\u00c7\\\u0130.exe"),
    ("prefix.exe", r"E:\Games\Mine2\x.exe"),
    # background tools in a store's library, and processes with no window (3.0 gate)
    ("wallpaper64.exe", r"D:\SteamLibrary\steamapps\common\wallpaper_engine\wallpaper64.exe"),
    ("LosslessScaling.exe", r"C:\Program Files (x86)\Steam\steamapps\common\Lossless Scaling\LosslessScaling.exe"),
    ("vrserver.exe", r"C:\Program Files (x86)\Steam\steamapps\common\SteamVR\bin\win64\vrserver.exe"),
    ("DXSETUP.exe", r"D:\SteamLibrary\steamapps\common\Steamworks Shared\_CommonRedist\DirectX\DXSETUP.exe"),
    ("hidden.exe", r"D:\SteamLibrary\steamapps\common\Elden Ring\Game\eldenring.exe", False),
    ("shown.exe", r"D:\SteamLibrary\steamapps\common\Elden Ring\Game\eldenring.exe", True),
    ("mine-hidden.exe", r"E:\Games\Mine\bin\mine.exe", False),
]
INSTALLS = [[], [r"E:\Games\Mine\bin"], [r"e:/games/mine/"], [r"E:\Games\Mine\bin\\"], [""],
            [r"C:\Users\x\Videos\DLSS5 Player"], [r"E:\Games\Mine"]]
EXCLUDE = [[], [r"C:\Users\x\AppData\Local\dlss5-autopilot\mirror", r"C:\Users\x\Videos\DLSS5 Player"],
           [r"D:\SteamLibrary"], [""]]
MONS = [[], [[0, 0, 1920, 1080]], [[0, 0, 2560, 1440], [-1920, 0, 0, 1080], [2560, -200, 4480, 880]]]
WINS = [[], [["Notepad", 101], ["Untitled - Notepad", 102], ["VLC media player", 103]],
        [["A", 1], ["a", 2], ["\u0130stanbul", 3], ["Stra\u00dfe", 4], ["x" * 300, 5], ["", 6]],
        [["YouTube - Edge", 7], ["youtube music", 8], ["Game  Window", 9], ["window: nested", 10]]]
TARGETS = ["", "   ", "screen 1", "Screen 2", "SCREEN 3", "screen 0", "screen 4", "screen  1 ", "screen x",
           "screen 1234", "screen \u0661", "screen -1", "screen", "screen ", "window: Notepad", "window: notepad",
           "window: ", "Notepad", "notepad", "Note", "pad", "vlc", "nothing", "a", "A", "istanbul", "\u0130stanbul",
           "STRASSE", "stra\u00dfe", "x", "youtube", "YouTube", "music", "window: nested", "window: window: nested",
           "nested", "Game  Window", " Notepad ", "\tscreen 1", "window:Notepad", 5 * "y"]


def requests(base: Path, games: list[Path]):
    yield {"op": "consts"}
    yield {"op": "default_dir"}
    for name in ("game.exe", "", "\u00e7.exe", "a" * 300):
        yield {"op": "refusal", "name": name}
    for inst in INSTALLS:
        for exc in EXCLUDE:
            yield {"op": "game_running", "procs": [list(p) for p in PROCS], "installs": inst, "exclude": exc}
            for p in PROCS:
                yield {"op": "game_running", "procs": [list(p)], "installs": inst, "exclude": exc}
    for mons in MONS:
        for wins in WINS:
            for t in TARGETS:
                yield {"op": "target_args", "target": t, "monitors": mons, "windows": wins}
    # ready(): the helper and a finished feeder record
    rec_ok = json.dumps({"complete": True, "path": "feeder"})
    cases = {
        "ok": {"dlss5-mirror.exe": b"MZ", "dlss5-autopilot.json": rec_ok.encode()},
        "nohelper": {"dlss5-autopilot.json": rec_ok.encode()},
        "norecord": {"dlss5-mirror.exe": b"MZ"},
        "unfinished": {"dlss5-mirror.exe": b"MZ", "dlss5-autopilot.json": b'{"complete": false, "path": "feeder"}'},
        "other": {"dlss5-mirror.exe": b"MZ", "dlss5-autopilot.json": b'{"complete": true, "path": "optiscaler"}'},
        "one": {"dlss5-mirror.exe": b"MZ", "dlss5-autopilot.json": b'{"complete": 1, "path": "feeder"}'},
        "bom": {"dlss5-mirror.exe": b"MZ", "dlss5-autopilot.json": b"\xef\xbb\xbf" + rec_ok.encode()},
        "list": {"dlss5-mirror.exe": b"MZ", "dlss5-autopilot.json": b"[1]"},
        "junk": {"dlss5-mirror.exe": b"MZ", "dlss5-autopilot.json": b"\xff\xfe{"},
        "nan": {"dlss5-mirror.exe": b"MZ", "dlss5-autopilot.json": b'{"complete": true, "path": "feeder", "x": NaN}'},
        "dup": {"dlss5-mirror.exe": b"MZ", "dlss5-autopilot.json": b'{"complete": false, "path": "feeder", "complete": true}'},
    }
    for name, files in cases.items():
        d = base / name
        d.mkdir(parents=True, exist_ok=True)
        for f, data in files.items():
            (d / f).write_bytes(data)
        yield {"op": "ready", "folder": str(d)}
    (base / "dirhelper" / "dlss5-mirror.exe").mkdir(parents=True, exist_ok=True)
    (base / "dirhelper" / "dlss5-autopilot.json").write_text(rec_ok)
    for name in ("dirhelper", "missing"):
        yield {"op": "ready", "folder": str(base / name)}
