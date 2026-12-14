r"""core/clip.py against the port: the effect toggle key read from
ReShade.ini, the on/off/on timeline, the drawtext label filter, the capture
region of a window, the whole ffmpeg command line, the -progress clock and
the output file name.

The recording itself (ffmpeg, window lookup, SendInput) is not ported.
"""
from __future__ import annotations

import random
from pathlib import Path

from core import clip

from . import touch
from .prefs import err


def _secs(req):
    sp = req.get("special")
    if sp:
        return float(sp)
    return req.get("s")


def _answer(req):
    op = req["op"]
    if op == "effect_key":
        return list(clip.effect_key(req["spec"]))
    if op == "read_effect_key":
        return list(clip.read_effect_key(Path(req["path"])))
    if op == "timeline":
        return [list(x) for x in clip.timeline(_secs(req))]
    if op == "toggles":
        return clip.toggles(_secs(req))
    if op == "label_filter":
        return clip.label_filter(_secs(req), req.get("font", ""))
    if op == "font_arg":
        return clip.font_arg(req["windir"])
    if op == "region_for":
        got = clip.region_for(tuple(req["rect"]), [tuple(m) for m in req["mons"]], req.get("gdi", False))
        return None if got is None else [got[0], list(got[1])]
    if op == "ffmpeg_command":
        reg = req.get("region")
        return clip.ffmpeg_command(req["ff"], req["out"], _secs(req), dda=req.get("dda", True),
                                   nvenc=req.get("nvenc", True), output_idx=req.get("idx", 0),
                                   region=tuple(reg) if reg else None, font=req.get("font", ""))
    if op == "progress_time":
        return clip.progress_time(req["line"])
    if op == "parse_request":
        return clip.parse_request(req["text"], req["now"])
    if op == "safe_name":
        return clip.safe_name(req["name"])
    if op == "out_path":
        return str(clip.out_path(Path(req["videos"]), req["name"], req["now"]))
    raise KeyError(op)


def py_answer(req: dict):
    try:
        return {"ok": _answer(req)}
    except Exception as e:
        return err(e)


SPECS = [None, "", "145,0,0,0", "145,1,0,0", "145,0,1,0", "145,0,0,1", "145,1,1,1", "0,0,0,0", "0", "x,1",
         "35", "35,1", "35,1,", "35,,1", "255,0,0,0", "256,0,0,0", "-1,0,0,0", " 120 , 1 ", "+45", "1_2",
         "\u0661\u0664\u0665", "9" * 30, "9" * 5000, ",", " ", "145,x,y,z,w", "145, 0 ,00,-0", "45\u3000,1",
         "145,0,0,0,1,1", "07", "0x91"]

SECONDS = [3, 2.999, 2, 0, -1, 4, 10, 10.5, 1 / 3 * 10, 59.999, 120, 120.0001, 121, 7, 11, 100, 99.9995,
           1e-300, 1e300, True, False, None, "10", [10]]


def fixtures(base: Path) -> list[Path]:
    out = []

    def game(name, ini):
        d = base / name
        d.mkdir(parents=True, exist_ok=True)
        if ini is not None:
            touch(d / "ReShade.ini", ini)
        out.append(d)
    game("Plain", "[INPUT]\nKeyEffects=145,0,0,0\n")
    game("Ctrl", "[INPUT]\r\nKeyEffects=35,1,0,0\r\n")
    game("Unbound", "[INPUT]\nKeyEffects=0,0,0,0\n")
    game("NoKey", "[INPUT]\nKeyScreenshot=44,0,0,0\n")
    game("NoIni", None)
    game("Empty", "")
    game("Bad", b"[INPUT]\nKeyEffects=\xff\xfe\n")
    game("U16", "[INPUT]\r\nKeyEffects=36,0,1,0\r\n".encode("utf-16"))
    game("Bom", b"\xef\xbb\xbf[INPUT]\nKeyEffects=120,0,0,1\n")
    game("Dup", "[INPUT]\nKeyEffects=36,0,0,0\nKeyEffects=37,0,0,0\n")
    game("Case", "[input]\nkeyeffects=38,0,0,0\n")
    game("Unicode \u00d6l\u00fcm", "[INPUT]\nKeyEffects=\u0661\u0664\u0665,1\n")
    return out


def requests(base: Path, games: list[Path]):
    for g in fixtures(base) + list(games):
        yield {"op": "read_effect_key", "path": str(g)}
    yield {"op": "read_effect_key", "path": str(base / "missing")}
    for spec in SPECS:
        yield {"op": "effect_key", "spec": spec}
    for s in SECONDS:
        for op in ("timeline", "toggles", "label_filter"):
            yield {"op": op, "s": s}
    for sp in ("nan", "inf", "-inf"):
        yield {"op": "timeline", "special": sp}
        yield {"op": "ffmpeg_command", "special": sp, "ff": "f", "out": "o"}
    rnd = random.Random(11)
    for _ in range(300):
        s = rnd.choice([rnd.randint(1, 130), round(rnd.uniform(2, 125), rnd.randint(0, 6))])
        yield {"op": "timeline", "s": s}
        yield {"op": "label_filter", "s": s, "font": "fontfile='C\\:/W/Fonts/x.ttf':"}
    for wd in ("C:\\Windows", "C:\\Windows\\", "C:/Windows/", "D:\\Win dows", "", "\\", "C:\\it's",
               "C:\\\u00c7\u00f6z", "\\\\server\\share\\win"):
        yield {"op": "font_arg", "windir": wd}
    mons1 = [[0, 0, 1920, 1080]]
    mons3 = [[0, 0, 2560, 1440], [-1920, 200, 0, 1280], [2560, -300, 6400, 1860]]
    # ultrawide: 21:9 3440x1440 primary, 32:9 5120x1440 and 3840x1080 beside it
    mons_uw = [[0, 0, 3440, 1440], [3440, 0, 8560, 1440], [-3840, 360, 0, 1440]]
    rects = [[0, 0, 1920, 1080], [0, 0, 1920, 1032], [-8, -8, 1928, 1088], [101, 51, 741, 412],
             [100, 100, 163, 300], [100, 100, 164, 164], [1900, 1000, 2500, 1600], [3000, 3000, 4000, 4000],
             [-1000, 300, -100, 900], [2000, 0, 3500, 900], [-1, -1, 0, 0], [5, 5, 4, 4],
             [-2 ** 61, -2 ** 61, 2 ** 61, 2 ** 61], [-1921, 199, 1, 1281], [0, 0, 0, 0],
             [0, 0, 3440, 1440], [3440, 0, 8560, 1440], [3432, -8, 8568, 1448], [-3840, 360, 0, 1440],
             [4000, 100, 7999, 1301]]
    for mons in (mons1, mons3, mons_uw, [], [[0, 0, 0, 0]], [[0, 0, 100, 100], [0, 0, 100, 100]]):
        for rc in rects:
            for gdi in (False, True):
                yield {"op": "region_for", "rect": rc, "mons": mons, "gdi": gdi}
    for _ in range(400):
        rc = [rnd.randint(-4000, 7000), rnd.randint(-2000, 3000)]
        rc += [rc[0] + rnd.randint(-10, 4000), rc[1] + rnd.randint(-10, 2500)]
        yield {"op": "region_for", "rect": rc, "mons": rnd.choice([mons1, mons3]), "gdi": rnd.random() < .5}
    for dda in (True, False):
        for nvenc in (True, False):
            for reg in (None, [0, 0, 1920, 1032], [-2, 13, 640, 360], [0, 0, 5120, 1440], [0, 0, 3440, 1440],
                        [0, 0, 3840, 1080]):
                for s in (3, 10, 4.5, 2, "x"):
                    yield {"op": "ffmpeg_command", "ff": "C:\\t\\ffmpeg.exe", "out": "C:\\V\\a b.mp4", "s": s,
                           "dda": dda, "nvenc": nvenc, "idx": rnd.randint(0, 3), "region": reg,
                           "font": "fontfile='C\\:/Windows/Fonts/segoeuib.ttf':"}
    for line in ("out_time_us=0", "out_time_us=1333333\n", "  out_time_us=2000000  ", "out_time_us=N/A",
                 "out_time_us=-9223372036854775807", "out_time_us=", "out_time_us=12x", "out_time_ms=5000",
                 "out_time=00:00:01.000000", "frame=12", "progress=continue", "", "out_time_us=" + "9" * 15,
                 "out_time_us=" + "9" * 16, "out_time_us=\u0661\u0662", "out_time_us= 5", "\u3000out_time_us=7\u3000",
                 "xout_time_us=5", "out_time_us=5\nout_time_us=6", "out_time_us=+5", "out_time_us=1_0"):
        yield {"op": "progress_time", "line": line}
    names = ["Cyberpunk2077", "Game Name", "..hidden..", "___", "", " ", "a/b\\c:d*e?f", "\u00d6l\u00fcm \u00c7ekim",
             "\u65e5\u672c\u8a9e", "x" * 100, "." * 70 + "a", "a" + "-" * 80, "_a_", "a\u200bb", "name.exe",
             "\U0001f600game", "tab\tname", "- dash -"]
    for n in names:
        yield {"op": "safe_name", "name": n}
    for now in (0, 1, 1_700_000_000, 1_765_571_609, 951_782_400, 4_107_542_399, 32_503_679_999,
                32_503_680_000, 253_402_300_800, -1, 2 ** 63 - 1, 1.5, 1e9, True, None, "5"):
        for v, n in (("C:\\Users\\X\\Videos", "Game"), ("C:/Users/X/Videos/", "\u00d6l\u00fcm"), ("rel", "")):
            yield {"op": "out_path", "videos": v, "name": n, "now": now}
    for _ in range(300):
        yield {"op": "out_path", "videos": "C:\\V", "name": "g", "now": rnd.randint(0, 32_503_679_999)}
    # the in-game add-on's request file
    now = 1_765_571_609
    bodies = ['{"seconds":20,"utc":%d}', '{"utc":%d}', '{"seconds":5,"utc":%d.5}', '{"seconds":2,"utc":%d}',
              '{"seconds":3,"utc":%d}', '{"seconds":120,"utc":%d}', '{"seconds":120.0,"utc":%d}',
              '{"seconds":120.0000001,"utc":%d}', '{"seconds":true,"utc":%d}', '{"seconds":"20","utc":%d}',
              '{"seconds":null,"utc":%d}', '{"seconds":NaN,"utc":%d}', '{"seconds":Infinity,"utc":%d}',
              '{"seconds":1e999,"utc":%d}', '{"seconds":%d}', '{"seconds":20,"utc":"%d"}', '{"seconds":20,"utc":true}',
              '{"seconds":20,"utc":NaN}', '{"seconds":20,"utc":-Infinity}', '[%d]', '%d', '"x"', 'null', '',
              ' {"utc":%d} ', '\ufeff{"utc":%d}', '\ufeff\ufeff{"utc":%d}', '{"utc":%d,"utc":0}', '{"utc":0,"utc":%d}',
              '{"utc":%d,}', '{"utc":%d', '{"seconds":1' + '0' * 400 + ',"utc":%d}', '{"Seconds":5,"utc":%d}',
              '{"seconds":-0.0,"utc":%d}', '{"seconds":7,"utc":%d}garbage', '[' * 5000 + ']' * 5000,
              '{"seconds":10,"utc":1' + '0' * 30 + '}', '{"seconds":10e0,"utc":%de0}', '\u3000{"utc":%d}',
              '{"utc":%d}\n', '{"seconds":20,"utc":%d,"x":{"y":[1,2,{"z":null}]}}']
    for b in bodies:
        for d in (0, -1, -120, -121, 5, 6, 3600, -86400):
            text = b % (now + d) if "%d" in b else b
            yield {"op": "parse_request", "text": text, "now": now}
    for _ in range(300):
        s = rnd.choice([rnd.randint(-5, 130), round(rnd.uniform(0, 130), 3)])
        u = now + rnd.choice([rnd.randint(-200, 20), round(rnd.uniform(-130, 10), 4)])
        yield {"op": "parse_request", "text": '{"seconds":%r,"utc":%r}' % (s, u), "now": now}
    for u in (now - 120.0000001, now - 119.9999999, now + 5.0000001, now + 4.9999999, float(now + 5)):
        yield {"op": "parse_request", "text": '{"utc":%r}' % u, "now": now}
