r"""core/compare.py against the port: where ReShade saves screenshots, which
image files are shots, when each was taken (the name's stamp first, read
as local time through the same C runtime call, then the modified time),
the before/after pair, the screenshot key's name and the export file name.

The Tk PNG export itself (export_side_by_side) is not ported.
"""
from __future__ import annotations

import os
import random
import time
from datetime import datetime
from pathlib import Path
from unittest import mock

from core import compare

from . import touch
from .prefs import err, set_attrs


def _answer(req):
    op = req["op"]
    p = req.get("path", "")
    if op == "save_path":
        return str(compare.save_path(Path(p)))
    if op == "taken":
        return compare.taken(Path(p))
    if op == "find":
        return [str(x) for x in compare.find_screenshots(Path(p))]
    if op == "pair":
        r = compare.pair([Path(x) for x in req["files"]])
        return None if r is None else [str(r[0]), str(r[1])]
    if op == "when":
        return compare.when(Path(p))
    if op == "key_name":
        return compare.key_name(req["spec"])
    if op == "screenshot_key":
        return compare.screenshot_key(Path(p))
    if op == "is_png":
        return compare.is_png(Path(p))
    if op == "is_ours":
        return compare.is_ours(Path(p))
    if op == "fit_factor":
        v = compare.fit_factor(req["w"], req["l"])
        return v if -2 ** 63 <= v < 2 ** 63 else str(v)
    if op == "export_name":
        now = req["now"]

        class T:
            @staticmethod
            def strftime(fmt, t=None):
                return time.strftime(fmt, time.localtime(now) if t is None else t)

            localtime = staticmethod(time.localtime)

        with mock.patch.object(compare, "time", T):
            return str(compare.export_name(Path(p)))
    if op == "naive_timestamp":
        return datetime(req["y"], req["mo"], req["d"], req["h"], req["mi"], req["s"]).timestamp()
    raise KeyError(op)


def py_answer(req: dict):
    try:
        return {"ok": _answer(req)}
    except Exception as e:
        return err(e)


def _shot(path: Path, mtime: float | None = None) -> Path:
    touch(path, b"\x89PNG")
    if mtime is not None:
        os.utime(path, (mtime, mtime))
    return path


def fixtures(base: Path) -> list[Path]:
    t = 1_700_000_000
    games = []

    def game(name, save=None, ini=None):
        d = base / name
        d.mkdir(parents=True, exist_ok=True)
        if ini is not None:
            touch(d / "ReShade.ini", ini)
        elif save is not None:
            touch(d / "ReShade.ini", f"[SCREENSHOT]\nSavePath={save}\n[INPUT]\nKeyScreenshot=44,1,0,0\n")
        games.append(d)
        return d

    d = game("Plain")
    _shot(d / "Plain 2024-05-01 12-30-45.png")
    _shot(d / "Plain 2024-05-01 12-33-10.png")
    _shot(d / "Plain 2024-05-01 12-33-10_2.png")
    _shot(d / "Plain 2024-05-01 13-00-00.jpg")
    _shot(d / "nostamp.JPEG", t + 100)
    _shot(d / "nostamp2.bmp", t + 50)
    _shot(d / "anim.gif", t)
    _shot(d / "dlss5_compare_2024-05-01 12-40-00.png")
    _shot(d / "DLSS5_COMPARE.png")
    _shot(d / "bad 2024-13-01 00-00-00.png", t + 10)
    _shot(d / "bad 2024-02-30 00-00-00.png", t + 11)
    _shot(d / "leap 2024-02-29 23-59-59.png")
    _shot(d / "bad 2023-02-29 10-00-00.png", t + 12)
    _shot(d / "late 2024-05-01 24-00-00.png", t + 13)
    _shot(d / "zero 0000-01-01 00-00-00.png", t + 14)
    _shot(d / "under_2024-05-01_12-34-56.png")
    _shot(d / "uni \u0662\u0660\u0662\u0664-\u0660\u0665-\u0660\u0661 \u0661\u0662-\u0663\u0660-\u0664\u0665.png")
    _shot(d / ".png", t + 1)
    _shot(d / "x.", t + 1)
    (d / "folder.png").mkdir(exist_ok=True)
    _shot(d / "hidden 2024-05-01 12-30-46.png")
    set_attrs(d / "hidden 2024-05-01 12-30-46.png", hidden=True)

    d = game("Rel", save="shots")
    _shot(d / "shots" / "Rel 2024-06-01 10-00-00.png")
    _shot(d / "shots" / "Rel 2024-06-01 10-04-00.png")
    _shot(d / "top 2024-06-01 10-02-00.png")
    game("RelDot", save=".\\shots\\")
    game("Up", save="..\\Plain")
    game("Quoted", save=f'  "{base / "Plain"}"  ')
    game("Self", save=str(base / "SELF").lower())
    game("Missing", save="nowhere\\deeper")
    game("Slashes", save=str(base / "Plain").replace("\\", "/") + "/")
    game("Empty", save="")
    game("QuotesOnly", save='""')
    game("Rooted", save="\\nonexistent-root-dir")
    game("Prefixed", save="\\\\?\\" + str(base / "Plain"))
    game("Unicode \u00d6l\u00fcm", save="\u00e7ekim")
    _shot(base / "Unicode \u00d6l\u00fcm" / "\u00e7ekim" / "a 2024-01-01 00-00-00.png")
    game("NoIni")
    game("BadIni", ini=b"[SCREENSHOT]\nSavePath=\xff\xfe\n[INPUT]\nKeyScreenshot=\n")
    game("U16", ini="[SCREENSHOT]\r\nSavePath=x\r\n".encode("utf-16"))
    d = game("Before1970")
    _shot(d / "old 1969-12-31 23-00-00.png")
    _shot(d / "new 2024-01-01 00-00-00.png")
    d = game("Epoch")
    _shot(d / "e 1970-01-01 00-00-00.png")
    d = game("Far")
    _shot(d / "f 3000-12-31 23-59-59.png")
    _shot(d / "g 3001-01-01 12-00-00.png")
    d = game("OldMtime")
    _shot(d / "plain.png", -86400 * 400)
    d = game("Ties")
    for i, n in enumerate(("b.png", "a.png", "C.png", "d.png")):
        _shot(d / n, t)
    # the pair window's edges: 299, 300 and 301 seconds apart
    for gap in (299, 300, 301, 300.5):
        d = game(f"Gap{gap}")
        _shot(d / "first.png", t)
        _shot(d / "second.png", t + gap)
        d = game(f"StampGap{gap}")
        _shot(d / "s 2024-01-01 00-10-00.png")
        _shot(d / f"s 2024-01-01 00-{10 + int(gap) // 60}-{int(gap) % 60:02d}.png")
    return games


SPECS = [None, "", "44,0,0,0", "44,1,0,0", "44,1,1,1", "44,,x,0", "0,0,0,0", "x,0", " 36 , 1 ", "999,0,0,0", "-5",
         "65", "90", "48", "57", "96", "105", "112", "135", "136", "220", "44,0,0,0,1,1", "\u0661\u0662", "1_2",
         "9" * 5000, "9" * 30, "+44", "44 ,", ",", "44,0", "44, 0 ,1", " ", "0", "00", "-0", "44\u3000,1"]


def requests(base: Path, games: list[Path]):
    for g in fixtures(base) + list(games):
        for op in ("save_path", "find", "screenshot_key"):
            yield {"op": op, "path": str(g)}
        try:
            names = [x for x in g.iterdir()][:40]
        except OSError:
            names = []
        for x in names:
            for op in ("taken", "when", "is_png", "is_ours"):
                yield {"op": op, "path": str(x)}
        try:
            shots = [str(x) for x in compare.find_screenshots(g)]
        except Exception:
            shots = [str(x) for x in names]
        yield {"op": "pair", "files": shots}
        yield {"op": "pair", "files": shots[::-1]}
        yield {"op": "pair", "files": shots[:1]}
    plain = base / "Plain"
    every = sorted(str(x) for x in plain.iterdir())
    for n in range(0, len(every) + 1, 3):
        yield {"op": "pair", "files": every[:n]}
    yield {"op": "pair", "files": [str(base / "Ties" / n) for n in ("a.png", "b.png")]}
    yield {"op": "pair", "files": [str(base / "nope1.png"), str(base / "nope2.png")]}
    yield {"op": "pair", "files": [str(plain / "Plain 2024-05-01 12-30-45.png"), str(plain / "Plain 2024-05-01 12-30-45.png")]}
    for spec in SPECS:
        yield {"op": "key_name", "spec": spec}
    for w, l in ((3840, 1920), (3841, 1920), (100, 0), (100, -5), (-100, 1920), (0, 1920), (2 ** 63 - 1, 1),
                 (1920, 1920), (1, 3), (5, 2), (7680, 1920), (2 ** 53 + 1, 2)):
        yield {"op": "fit_factor", "w": w, "l": l}
    for now in (1_700_000_000, 1_700_000_000.999, 0, 86400 * 365 * 40.5, 32535215999, 32535216000, -1, 1e20):
        yield {"op": "export_name", "path": str(base / "Plain"), "now": now}
    for p in ("a.PNG", "a.png.jpg", ".png", "x", "dir/x.Png", "x.png "):
        yield {"op": "is_png", "path": p}
        yield {"op": "is_ours", "path": p}
    # local time: every hour across the years this zone changed its clocks
    rnd = random.Random(7)
    for year in list(range(1970, 2031)) + [2100, 2500, 2999, 3000]:
        for mo, d in ((3, 25), (3, 26), (3, 27), (3, 28), (3, 29), (3, 30), (3, 31), (10, 25), (10, 26),
                      (10, 27), (10, 28), (10, 29), (10, 30), (10, 31), (9, 1), (4, 1), (11, 1)):
            for h in (0, 1, 2, 3, 4, 23):
                yield {"op": "naive_timestamp", "y": year, "mo": mo, "d": d, "h": h, "mi": 30, "s": 0}
        for _ in range(10):
            yield {"op": "naive_timestamp", "y": year, "mo": rnd.randint(1, 12), "d": rnd.randint(1, 28),
                   "h": rnd.randint(0, 23), "mi": rnd.randint(0, 59), "s": rnd.randint(0, 59)}
    for args in ((1969, 12, 31, 23, 59, 59), (1970, 1, 1, 0, 0, 0), (1970, 1, 1, 3, 0, 0), (1970, 1, 1, 2, 59, 59),
                 (3001, 1, 1, 7, 59, 59), (3001, 1, 1, 10, 59, 59), (3001, 1, 1, 11, 0, 0), (9999, 12, 31, 23, 59, 59),
                 (1, 1, 1, 0, 0, 0), (2024, 2, 29, 0, 0, 0), (2023, 2, 29, 0, 0, 0), (2000, 2, 29, 0, 0, 0),
                 (1900, 2, 29, 0, 0, 0), (2024, 4, 31, 0, 0, 0), (2024, 0, 1, 0, 0, 0), (2024, 1, 0, 0, 0, 0)):
        y, mo, d, h, mi, s = args
        yield {"op": "naive_timestamp", "y": y, "mo": mo, "d": d, "h": h, "mi": mi, "s": s}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
def _taken_fixed(path):
    """compare-stamp: core/'s taken() with every refusal of the name's date
    (ValueError, OSError, OverflowError) falling back to the file's time."""
    m = compare._STAMP.search(path.stem)
    if m:
        try:
            return datetime(*map(int, m.groups())).timestamp()
        except (ValueError, OSError, OverflowError):
            pass
    try:
        return path.stat().st_mtime
    except OSError:
        return 0.0


def py_fixed(req):
    if req.get("op") not in ("taken", "find", "pair", "when"):
        return None
    old = compare.taken
    compare.taken = _taken_fixed
    try:
        return {"id": "compare-stamp", "ans": py_answer(req)}
    finally:
        compare.taken = old


def FIXED(base):
    p = touch(base / "fix" / "shot 1969-12-31 23-00-00.png", b"x")
    os.utime(p, (1764000000, 1764000000))
    return [{"id": "compare-stamp", "req": {"op": "taken", "path": str(p)},
             "py": {"err": "OSError"}, "rs": {"ok": 1764000000.0}}]
