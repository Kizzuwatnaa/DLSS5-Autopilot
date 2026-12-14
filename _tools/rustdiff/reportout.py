r"""core/reportout.py against the port.

Both sides write into the scratch log folder rust_diff.py points core.log
and the probes at (DLSS5_LOG_DIR), under reports\. A file name carries the
clock, so the stamp is masked; the bytes of a saved report are compared
whole. A zip is compared by what is in it - name, compression, every
byte - and across: Python's zipfile reads the port's zip and the port's
reader reads Python's, so a zip only one side can read is a difference.
The browser and the clipboard are the caller's functions: they answer
True, False or raise.
"""
from __future__ import annotations

import itertools
import json
import os
import re
import zipfile
from pathlib import Path
from unittest.mock import patch

from core import reportout
from core.diagnose import model


def _mask(p: Path):
    n = re.sub(r"\d{8}-\d{6}(\.[^.]+)$", r"STAMP\1", p.name)
    return [p.parent.name, n]


def _entries(p: Path):
    try:
        with zipfile.ZipFile(p) as z:
            return [[i.filename, i.compress_type, z.read(i.filename).hex()] for i in z.infolist()]
    except Exception as e:  # what the reader made of it
        return "!" + type(e).__name__


def _outcome(v):
    def f(*_a):
        if v == "raise":
            raise RuntimeError("x")
        return v
    return f


def py_answer(req: dict):
    op = req["op"]
    try:
        if op == "slug":
            return {"ok": reportout._slug(req["name"])}
        if op == "line_for":
            return {"ok": reportout.line_for(req["cut"], req["opened"], req["clip_ok"], None)}
        if op == "save_text":
            p = reportout.save_text(req["body"], req["name"])
            return {"ok": None if p is None else [_mask(p), p.read_bytes().hex()]}
        if op == "save_zip":
            with patch.object(model, "STANDALONE_LOG", Path(req["standalone_log"])):
                p = reportout.save_zip(req["body"], req.get("dir"), req["name"])
            if p is None:
                return {"ok": None}
            out = [_mask(p), _entries(p)]
            # moved aside, so the port's zip of the same second stands alone
            # and the next question can read each side's with the other's reader
            p.replace(p.with_name(p.stem + ".py.zip"))
            return {"ok": out}
        if op == "probe_excerpt":
            return {"ok": reportout.probe_excerpt(req.get("dir"))}
        if op == "read_cross":
            d = reportout.reports_dir()
            hits = sorted(x for x in d.glob(f"report-{req['tag']}-*.zip") if not x.name.endswith(".py.zip"))
            return {"ok": _entries(hits[-1]) if hits else None}
        if op == "deliver":
            link = None
            if req["link"] is not None:
                lv = req["link"]
                link = (lambda _c: (lv[0], lv[1])) if isinstance(lv, list) else _outcome("raise")
            d = reportout.deliver(req["body"], req["url"], req["cut"], _outcome(req["clip"]),
                                  _outcome(req["opener"]), req["name"], link)
            return {"ok": {"cut": d.cut, "opened": d.opened, "clip_ok": d.clip_ok,
                           "saved": None if d.saved is None else _mask(d.saved), "text": d.text}}
    except Exception as e:
        return {"err": type(e).__name__}
    raise KeyError(op)


def requests(base: Path, games: list[Path]):
    for name in ("", None, "Half-Life 2", "  ", "\u00e9\u00e8 x/y\\z", "a" * 80, "---a--b---", 5, "ABC123",
                 "\u0661\u0662", "x.y.z"):
        yield {"op": "slug", "name": name}
    for cut, opened, clip in itertools.product((False, True), repeat=3):
        yield {"op": "line_for", "cut": cut, "opened": opened, "clip_ok": clip}
    bodies = ["", "short\n", "line\r\nwith\rcr\nand\u2028sep", "\u4e2d\u6587 " * 3000, "x" * 70000]
    for i, b in enumerate(bodies):
        yield {"op": "save_text", "body": b, "name": f"Game {i}"}
    g = base / "Game"
    g.mkdir(parents=True, exist_ok=True)
    (g / "ReShade.log").write_bytes(b"reshade\r\n" * 10)
    (g / "dlss5-feed.log").write_bytes(b"\xff\xfe feed")
    (g / "Logs").mkdir(exist_ok=True)
    (g / "Logs" / "opti.log").write_bytes(b"opti")
    (g / "host64").mkdir(exist_ok=True)
    (g / "host64" / "dlss5-feed-host.log").write_bytes(b"host" * 10)
    (g / "dlss5-bridge.log").mkdir(exist_ok=True)            # a folder where a log goes
    # the in-game probe's heartbeat: the zip carries its whitelisted excerpt,
    # never the exe path, pid or typed note
    (g / "dlss5-probe.json").write_text(json.dumps({
        "probe": "dlss5-probe", "probe_version": "1.0.0", "pid": 77, "exe": "C:\\Users\\me\\Game.exe",
        "api": "d3d11", "presents": 900, "effect_frames": 880, "frame_ms_avg": 16.6667,
        "techniques_enabled": ["DLSS5_Feed.fx:DLSS5_Feed", "x\ny"], "user_verdict": "works",
        "user_verdict_utc": "2026-12-12T20:16:00Z", "user_note": "private words",
        "back_buffer": {"width": 2560, "height": 1440, "format_name": "r10g10b10a2_unorm", "format": 24},
        "started_utc": "2026-12-12T20:15:30.004Z"}), encoding="utf8")
    bad = base / "BadProbe"
    bad.mkdir(exist_ok=True)
    (bad / "dlss5-probe.json").write_bytes(b"{not json")
    for d in (str(g), str(bad), str(base / "none"), "", None):
        yield {"op": "probe_excerpt", "dir": d}
    big = base / "Big"
    big.mkdir(exist_ok=True)
    (big / "ReShade.log").write_bytes(os.urandom(64) + b"y" * (5 << 20))
    sa = base / "sa.log"
    sa.write_bytes(b"standalone")
    for i, (d, b) in enumerate(((str(g), "report body \u00e9"), (None, "no dir"), (str(big), "big"),
                                (str(base / "none"), ""), ("", "empty dir"))):
        tag = f"z{i}"
        for s in (str(sa), str(base / "nosa.log")):
            yield {"op": "save_zip", "body": b, "dir": d, "name": tag, "standalone_log": s}
            yield {"op": "read_cross", "tag": tag, "_s": s}
    for clip, opener, link, cut in itertools.product((True, False, "raise", 0), (True, False, "raise"),
                                                     (None, ["https://x/new", True], ["u", False], "raise"),
                                                     (False, True)):
        yield {"op": "deliver", "body": "b\n", "url": "https://x", "cut": cut, "clip": clip, "opener": opener,
               "link": link, "name": "deliver"}
