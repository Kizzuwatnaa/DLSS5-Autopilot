r"""core/remixlist.py against the port: the signpost tables, match() on a
game's name/exe/folder, and for_library over game-like objects with
missing or wrongly typed attributes.
"""
from __future__ import annotations

import dataclasses
from pathlib import Path
from types import SimpleNamespace

from core import remixlist


def _entry(e):
    return None if e is None else dataclasses.asdict(e)


def _game(d: dict):
    g = SimpleNamespace()
    for k, v in d.items():
        if k in ("exe", "folder") and isinstance(v, str):
            v = Path(v)
        setattr(g, k, v)
    return g


def py_answer(req: dict):
    op = req["op"]
    try:
        if op == "match":
            kw = {k: req[k] for k in ("name", "exe", "folder") if k in req}
            return {"ok": _entry(remixlist.match(**kw))}
        if op == "for_library":
            games = [_game(d) for d in req["games"]]
            idx = {id(g): i for i, g in enumerate(games)}
            return {"ok": [[idx[id(g)], e.mod]
                           for g, e in remixlist.for_library(games)]}
        if op == "tables":
            return {"ok": {
                "MODS": [_entry(e) for e in remixlist.MODS],
                "BUILT_IN": [_entry(e) for e in remixlist.BUILT_IN],
                "MORE": [list(x) for x in remixlist.MORE],
                "RULE_OF_THUMB": remixlist.RULE_OF_THUMB,
            }}
    except Exception as e:  # noqa: BLE001 - the class is the answer
        return {"err": type(e).__name__}
    return {"err": f"unknown op {op}"}


NAMES = ["", " ", "\x1c", "\t\n", "_", "GTA_IV", "Grand Theft Auto IV", "GRAND THEFT AUTO IV",
         "grand_theft_auto_iv", "gtaiv.exe", "GTAIV", "Thief", "Thief Gold", "thief_gold",
         "Portal with RTX", "PortalRTX", "Portal", "Half-Life 2 RTX", "HL2RTX", "Half-Life 2",
         "Assassin's Creed II", "AssassinsCreedIIGame.exe", "Assassin\u2019s Creed II",
         "Vampire Survivors", "Bloodlines 2", "Prince of Persia", "Garry's Mod", "gmod",
         "Saints Row 2", "Saints_Row_The_Third", "Underground 2", "speed2.exe",
         "\u0130stanbul", "\u03a3\u0391\u03a3", "Stra\u00dfe", "STRASSE \u1e9e",
         "Deus Ex: Human Revolution", "deus\u00a0ex", "Morrowind", "OpenMW", "Red Faction",
         "Cry of Fear", "Chess Titans", "Dungeon Keeper", "Silent Storm", "Populous",
         "Total Overdose", "Vice City", "prelude rtx", "x" * 5000 + "garry"]
BAD = [5, 0, None, True, False, [], ["thief"], {}, {"a": 1}, 1.5]


def requests(base: Path, games: list[Path]):
    yield {"op": "tables"}
    for n in NAMES:
        yield {"op": "match", "name": n}
        yield {"op": "match", "exe": n}
        yield {"op": "match", "folder": n}
        yield {"op": "match", "name": "nothing", "exe": n, "folder": "D:\\x"}
    yield {"op": "match"}
    for a in NAMES[:6]:
        for b in NAMES[5:12]:
            yield {"op": "match", "name": a, "exe": b, "folder": "C:\\Games\\" + b}
    for bad in BAD:
        yield {"op": "match", "name": bad}
        yield {"op": "match", "exe": bad, "name": "thief"}
        yield {"op": "match", "folder": bad}
    lib = []
    for n in NAMES:
        lib.append({"name": n, "exe": f"C:\\G\\{n}.exe", "folder": f"C:\\G\\{n}"})
        lib.append({"folder": f"D:/SteamLibrary/steamapps/common/{n}/"})
        lib.append({"exe": n})
    for bad in BAD:
        if isinstance(bad, (list, dict, float)) and bad:
            continue  # str() of these is Python repr; not a shape a Game has
        lib.append({"name": bad, "folder": "thief"})
        lib.append({"exe": bad, "name": "thief"})
        lib.append({"folder": bad, "name": "thief"})
    lib.append({"exe": ["x"], "name": "thief"})
    lib.append({"name": ["x"], "folder": "thief"})
    lib.append({"exe": "", "folder": "", "name": ""})
    lib.append({"folder": ""})
    lib.append({})
    for gdir in games:
        exes = sorted(gdir.glob("*.exe"))[:1]
        lib.append({"name": gdir.name, "folder": str(gdir),
                    "exe": str(exes[0]) if exes else None})
        for p in gdir.parents:
            lib.append({"name": p.name, "folder": str(p)})
            yield {"op": "match", "name": p.name, "folder": str(p)}
        yield {"op": "match", "name": gdir.name, "folder": str(gdir),
               "exe": exes[0].name if exes else ""}
    yield {"op": "for_library", "games": lib}
    for i in range(0, len(lib), 7):
        yield {"op": "for_library", "games": lib[i:i + 7]}
    yield {"op": "for_library", "games": []}
