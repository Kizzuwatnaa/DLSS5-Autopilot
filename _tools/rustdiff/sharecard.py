r"""core/sharecard.py against the port: the card's whole plan (every text,
rectangle and picture slot) over every state - screenshot, clip frame and
benchmark there or missing, long and hostile names, odd picture shapes -
the file finders over a folder of right and wrong names, the out path and
its -2..-9, and make() end to end: the file each side writes is a PNG of
the plan's size (the pixels of two font engines are not compared).

Every answer is json.dumps of the result.
"""
from __future__ import annotations

import json
from pathlib import Path

from core import benchmark as B
from core import sharecard as C

NOW = 1765600000


def _answer(req):
    op = req["op"]
    if op == "safe_name":
        return C.safe_name(req["name"])
    if op == "place":
        return str(C.place(req["kind"], req.get("env") or {}))
    if op == "find_shot":
        return C.find_shot(req["folder"], req["stem"])
    if op == "find_clip":
        return C.find_clip(req["folder"], req["stem"])
    if op == "stamp":
        return C.stamp(req["now"])
    if op == "out_path":
        return C.out_path(req["folder"], req["stem"], req["now"])
    if op == "fit":
        return C.fit(req["iw"], req["ih"], req["box"])
    if op == "plan":
        bench = json.loads(req["bench"]) if req.get("bench") is not None else None
        return C.plan(req.get("game", ""), req.get("stem", ""), req.get("gpu", ""), req.get("driver", ""),
                      req.get("route", ""), bench, req.get("shot"), req.get("clip"), req.get("version", ""),
                      req["now"])
    if op == "font_file":
        return C.font_file(req["bold"], req.get("windir")) is not None
    if op == "load":
        im = C.load(req["path"])
        return [im.width, im.height] if im is not None else None
    if op == "make":
        bench = json.loads(req["bench"]) if req.get("bench") is not None else None
        try:
            out = C.make(req.get("game", ""), req.get("exe"), route=req.get("route", ""),
                         gpu_name=req.get("gpu", ""), driver=req.get("driver", ""), bench=bench,
                         version=req.get("version", ""), pictures=req.get("pictures"),
                         videos=req.get("videos"), clip=req.get("clip") or False, now=req.get("now"))
        except C.CardError as e:
            return ["CardError", str(e)]
        im = C.load(out)
        tmp = Path(out + ".tmp").exists()
        Path(out).unlink()
        return [Path(out).name, im.width if im else 0, im.height if im else 0, tmp]
    raise KeyError(op)


def py_answer(req):
    try:
        return {"ok": json.dumps(_answer(req))}
    except Exception as e:
        return {"err": type(e).__name__}


def _png(p: Path, w: int, h: int, color=(40, 90, 160)):
    from PIL import Image
    Image.new("RGB", (w, h), color).save(p, "PNG")


def requests(base: Path, games: list[Path]):
    base = Path(base)
    pics = base / "Pictures" / C.FOLDER
    vids = base / "Videos" / C.FOLDER
    pics.mkdir(parents=True)
    vids.mkdir(parents=True)
    for n in ("Game-20261212T202304Z.png", "game-20261212T202304Z-2.png", "GAME-20261212t202305z.png",
              "Game-20261212T202304Z-9.png", "Game-20261212T202304Z-1.png", "Game-2026121T202304Z.png",
              "Game-card-20261213T000000Z.png", "Game-benchmark-20261213T000000Z.png", "Other-20271212T202304Z.png",
              "Game-20261212T202304Z.PNG.tmp", "Game-20261212T202304Z.jpg", "My Game-20251212T202304Z.png",
              "Game-20261212T202306Z-10.png"):
        (pics / n).write_bytes(b"x")
    for n in ("Game-20261212-202304Z.mp4", "Game-20261213-202304Z.MP4", "Game-20261213-202304.mp4",
              "My_Game-20261213-202304Z.mp4", "game-20261214-000000z.mp4", "Other-20991213-202304Z.mp4"):
        (vids / n).write_bytes(b"x")
    for stem in ("Game", "game", "GAME", "My Game", "My_Game", "Other", "x", "", "Game-card"):
        yield {"op": "find_shot", "folder": str(pics), "stem": stem}
        yield {"op": "find_clip", "folder": str(vids), "stem": stem}
    yield {"op": "find_shot", "folder": str(base / "nope"), "stem": "Game"}
    for name in ("Cyberpunk 2077", "", "...", "a/b\\c:d", "\u00f6\u00e4 game", "x" * 100, " _game_. "):
        yield {"op": "safe_name", "name": name}
    for kind in ("Pictures", "Videos"):
        for env in ({"USERPROFILE": "C:\\Users\\me"}, {"USERPROFILE": "", "HOME": "C:/home/me"},
                    {"HOME": "D:\\h"}):
            yield {"op": "place", "kind": kind, "env": env}
    for now in (0, NOW, 32503679999, 32503680000, -1):
        yield {"op": "stamp", "now": now}
    out = base / "out"
    out.mkdir()
    for k in range(11):
        yield {"op": "out_path", "folder": str(out), "stem": "Game", "now": NOW}
        p = Path(C.out_path(out, "Game", NOW)) if k < 9 else None
        if p:
            p.write_bytes(b"x")
    yield {"op": "out_path", "folder": str(out), "stem": "\u00f6 x", "now": NOW}
    for iw, ih in ((2560, 960), (1920, 2160), (4, 3), (16, 9), (1, 10000), (10000, 1), (1024, 640), (7680, 2160),
                   (3, 4), (1023, 641)):
        for box in (list(C.SHOT_BOX), list(C.CLIP_BOX), [0, 0, 1, 1], [5, 7, 300, 301]):
            yield {"op": "fit", "iw": iw, "ih": ih, "box": box}
    for bold in (False, True):
        yield {"op": "font_file", "bold": bold}
        yield {"op": "font_file", "bold": bold, "windir": str(base)}
    # plans
    good = '{"probe": "dlss5-probe", "probe_version": "0.4.0", "utc": %d, "api": "d3d12", "width": 2560, ' \
           '"height": 1440, "seconds": 60, "on": {"frames": 3480, "avg_ms": 17.2, "p1_low_ms": 24.1}, ' \
           '"off": {"frames": 4320, "avg_ms": 13.9}}' % (NOW - 30)
    benches = [None, "null", "{}", "[]", json.dumps(B.parse(good, NOW)[1]),
               '{"on": {"frames": 30, "avg_ms": 5}, "off": {"frames": 30, "avg_ms": 6}}',
               '{"on": {"frames": 30, "avg_ms": 5}, "off": {"frames": 30}}', good]
    shots = [None, ["C:/p/a.png", 2560, 960], ["C:/p/b.png", 1920, 2160], ["C:/p/c.png", 1, 1]]
    clips = [None, ["C:/v/f.png", 1920, 1080]]
    names = [("Cyberpunk 2077", "Cyberpunk2077"), ("", "stem"), ("", ""), ("A" * 60, "a"),
             ("  many   spaces\there\u2003x ", "s"), ("\u00f6\u00e4\u00fc " * 20, "u")]
    gpus = [("NVIDIA GeForce RTX 4060 Ti", "616.64", "optiscaler"), ("", "", ""), ("G" * 50, "1" * 30, "feeder"),
            ("x", "d", "nope"), ("x", "d", "standalone")]
    i = 0
    for b in benches:
        for sh in shots:
            for cl in clips:
                for nm in names:
                    g = gpus[i % len(gpus)]
                    i += 1
                    yield {"op": "plan", "game": nm[0], "stem": nm[1], "gpu": g[0], "driver": g[1], "route": g[2],
                           "bench": b, "shot": sh, "clip": cl, "version": "3.0.0", "now": NOW + i}
    for now in (-1, 32503680000):
        yield {"op": "plan", "game": "g", "stem": "g", "version": "3", "now": now}
    # pictures read whole, and make() end to end
    pp = base / "png"
    pp.mkdir()
    _png(pp / "wide.png", 2560, 960)
    _png(pp / "tall.png", 960, 2160)
    (pp / "bad.png").write_bytes(b"\x89PNG\r\n\x1a\n" + b"x" * 40)
    (pp / "txt.png").write_text("hello")
    from PIL import Image
    Image.new("RGB", (64, 48)).save(pp / "jpeg.png", "JPEG")
    Image.new("RGBA", (64, 48), (1, 2, 3, 4)).save(pp / "rgba.png", "PNG")
    Image.new("L", (64, 48), 9).save(pp / "grey.png", "PNG")
    for n in ("wide.png", "tall.png", "bad.png", "txt.png", "jpeg.png", "rgba.png", "grey.png", "none.png"):
        yield {"op": "load", "path": str(pp / n)}
    _png(pics / "Game-20271212T202304Z.png", 2560, 960, (200, 120, 40))
    _png(pics / "Broken-20271212T202304Z.png", 10, 10)
    (pics / "Broken-20281212T202304Z.png").write_bytes(b"\x89PNG\r\n\x1a\nbroken")
    for exe, game in ((str(base / "g" / "Game.exe"), "Game"), (None, "Game"), (str(base / "Broken.exe"), "Broken"),
                      (str(base / "Nothing.exe"), "Nothing here"), (None, "")):
        for b in (None, json.dumps(B.parse(good, NOW)[1])):
            for clip in (None, str(pp / "wide.png"), str(pp / "bad.png")):
                yield {"op": "make", "game": game, "exe": exe, "route": "feeder", "gpu": "RTX 4060 Ti",
                       "driver": "616.64", "bench": b, "version": "3.0.0", "pictures": str(pics),
                       "videos": str(vids), "clip": clip, "now": NOW}
    yield {"op": "make", "game": "g", "exe": None, "pictures": str(pp / "wide.png" / "x"), "videos": str(vids),
           "now": NOW}
