"""The deck and captures pages' decisions without the window: which files in
the capture folders are what, whose game they belong to, which games a
streaming server lists for us, and whether this machine is a Steam Deck.

Pure functions over what the pages read from disk on a worker; the Rust
twin is rust/crates/ctl/src/media.rs (rust_diff ctl, op "media").

The names come from the writers: the probe add-on saves its on/off
screenshot as `<exe stem>-<UTC yyyymmddThhmmssZ>.png` (`-2` .. `-9` for a
second shot in the same second) under %USERPROFILE%\\Pictures\\DLSS5-Autopilot
(_research/probe/README.md), clip.py its clip as
`<safe name>-<UTC yyyymmdd-hhmmss>Z.mp4` under Videos\\DLSS5-Autopilot. A
benchmark card is `<exe stem>-benchmark-<UTC yyyymmddThhmmssZ>.png` and a share
card (core/sharecard.py) `<safe exe stem>-card-<UTC yyyymmddThhmmssZ>.png`, both
in the pictures folder with the same `-2` .. `-9` rule.
"""
from __future__ import annotations

import json
import re

FOLDER = "DLSS5-Autopilot"
# the folders under the person's profile that hold captures, in this order
PLACES = ("Pictures", "Videos")
MARK = "x-dlss5-autopilot"          # stream.MARK
# Steam Deck boards: LCD "Jupiter", OLED "Galileo" (linux crate hw.rs)
DECK_BOARDS = ("jupiter", "galileo")
KINDS = {"onoff": "on / off", "clip": "clip", "bench": "benchmark", "card": "share card"}
_ASCII = str.maketrans("ABCDEFGHIJKLMNOPQRSTUVWXYZ", "abcdefghijklmnopqrstuvwxyz")


def low(s: str) -> str:
    """ASCII-only lower case: the names these writers make are matched
    without Unicode case rules that differ between languages."""
    return str(s).translate(_ASCII)


def is_deck(product: str, board: str = "") -> bool:
    """A Steam Deck by its DMI/SMBIOS names (either one is enough)."""
    names = {low(product or "").strip(), low(board or "").strip()}
    return any(b in names for b in DECK_BOARDS)


def _digits(s: str) -> bool:
    return bool(s) and all("0" <= c <= "9" for c in s)


def _stamp(base: str, sep: str):
    """(stem, day, time) when base ends with '-' day sep time 'Z', else None."""
    if len(base) < 18:
        return None
    tail = base[-17:]
    if tail[0] != "-" or low(tail[9]) != sep or low(tail[16]) != "z":
        return None
    day, tod = tail[1:9], tail[10:16]
    if not (_digits(day) and _digits(tod)):
        return None
    return base[:-17], day, tod


def parse(name: str):
    """(kind, game stem, sort stamp, shown stamp) for a capture file name, or None."""
    n = str(name)
    ext = low(n[-4:])
    base = n[:-4]
    hit = None
    if ext == ".png":
        nth = "1"
        if len(base) > 2 and base[-2] == "-" and base[-1] in "23456789":
            hit = _stamp(base[:-2], "t")
            nth = base[-1]
        if hit is None:
            hit = _stamp(base, "t")
            nth = "1"
        if hit is None:
            return None
        stem, day, tod = hit
        kind = "onoff"
        if low(stem).endswith("-benchmark"):
            kind, stem = "bench", stem[:-10]
        elif low(stem).endswith("-card"):
            kind, stem = "card", stem[:-5]
    elif ext == ".mp4":
        hit = _stamp(base, "-")
        if hit is None:
            return None
        stem, day, tod = hit
        kind, nth = "clip", "1"
    else:
        return None
    if not stem.strip():
        return None
    shown = f"{day[:4]}-{day[4:6]}-{day[6:]} {tod[:2]}:{tod[2:4]}"
    return kind, stem, day + tod + nth, shown


def safe_name(name: str) -> str:
    """clip.safe_name: the name a clip is saved under."""
    s = re.sub(r"[^A-Za-z0-9._-]+", "_", str(name)).strip("._ ")[:60].strip("._ ")
    return s or "clip"


def game_keys(exe_stem: str, dir_name: str) -> list[str]:
    """Every stem a capture of this game can carry, lower case: the probe
    names it after the exe, clip.py after the exe or the folder."""
    out: list[str] = []
    for k in (exe_stem, safe_name(exe_stem) if exe_stem else "", dir_name,
              safe_name(dir_name) if dir_name else ""):
        k = low(k or "")
        if k and k not in out:
            out.append(k)
    return out


def group(files, games) -> list[dict]:
    """The captures, one group per game, newest group first.

    files: [[path, name, size], ...] as listed; games: [[name, exe stem,
    folder name], ...] from the library. A stem no game claims is a group
    of its own under the stem. Items inside a group newest first; a file
    that is not a capture, or a row of the wrong shape, is left out."""
    owner: dict[str, str] = {}
    for g in games if isinstance(games, list) else []:
        if not (isinstance(g, list) and len(g) == 3 and all(isinstance(x, str) for x in g)):
            continue
        for k in game_keys(g[1], g[2]):
            owner.setdefault(k, g[0])
    groups: dict[str, dict] = {}
    for f in files if isinstance(files, list) else []:
        if not (isinstance(f, list) and len(f) == 3 and isinstance(f[0], str) and isinstance(f[1], str)
                and isinstance(f[2], int) and not isinstance(f[2], bool) and 0 <= f[2] < 2 ** 63):
            continue
        path, name, size = f
        p = parse(name)
        if p is None:
            continue
        kind, stem, stamp, shown = p
        game = owner.get(low(stem))
        key = low(game if game is not None else stem)
        gr = groups.get(key)
        if gr is None:
            gr = groups[key] = {"game": game if game is not None else stem, "known": game is not None,
                                "items": [], "newest": ""}
        gr["items"].append({"path": path, "name": name, "kind": kind, "label": KINDS[kind],
                            "stamp": stamp, "shown": shown, "size": size_text(size)})
        if stamp > gr["newest"]:
            gr["newest"] = stamp
    out = list(groups.values())
    for gr in out:
        gr["items"].sort(key=lambda it: (it["stamp"], low(it["name"])), reverse=True)
    out.sort(key=lambda gr: (gr["newest"], low(gr["game"])), reverse=True)
    return out


def size_text(n: int) -> str:
    """A file size as the cards show it (tenths rounded half up)."""
    mb = 1024 * 1024
    if n >= mb:
        t = (n * 10 + mb // 2) // mb
        return f"{t // 10}.{t % 10} MB"
    if n >= 1024:
        return f"{n // 1024} KB"
    return f"{n} B"


def stream_listed(text: str) -> list[str]:
    """The game folders a server's apps.json holds entries of ours for (MARK),
    in file order, once each. Foreign input: anything unreadable is none."""
    try:
        doc = json.loads(text)
    except (ValueError, TypeError, RecursionError):
        return []
    apps = doc.get("apps") if isinstance(doc, dict) else None
    out: list[str] = []
    for a in apps if isinstance(apps, list) else []:
        if isinstance(a, dict):
            k = a.get(MARK)
            if isinstance(k, str) and k and k not in out:
                out.append(k)
    return out
