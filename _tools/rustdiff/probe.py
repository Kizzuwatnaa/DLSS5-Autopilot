r"""core/probe.py against the port: the heartbeat parse over every shape a
foreign writer could leave (wrong types, bools for ints, NaN, huge ints,
lone surrogates, BOM, truncation, nesting), the UTC clock, the launch tie
(since/pid), state(), user_answer() and the VRAM line.
"""
from __future__ import annotations

import json
import random
from pathlib import Path

from core import probe

from .prefs import err

GOOD = {
    "probe": "dlss5-probe", "probe_version": "0.4.0", "reshade_api_version": 20, "pid": 8900,
    "exe": "C:\\Games\\X\\game.exe", "reason": "tick", "api": "d3d11",
    "back_buffer": {"width": 1920, "height": 1080, "format": 87, "format_name": "b8g8r8a8_unorm"},
    "swapchains_inited": 1, "presents": 5120, "reshade_presents": 5120, "effect_runtimes": 1,
    "effect_runtimes_total": 1, "effect_frames": 5080, "frame_ms_last": 16.6, "frame_ms_avg": 16.7,
    "techniques_total": 3, "techniques_enabled": ["DLSS5_Feed.fx:DLSS5_Feed", "SMAA.fx:SMAA"],
    "frames_last_120": 120, "effect_frames_last_120": 118, "frame_ms_avg_2s": 16.7,
    "effects_cost_ms": 3.1, "vram_used_mb": 6963, "vram_budget_mb": 8192,
    "bench_state": "idle", "bench_msg": "",
    "user_verdict": "works", "user_verdict_utc": "2026-12-12T20:15:30.004Z",
    "user_note": "fps fine", "started_utc": "2026-12-12T20:14:33.189Z",
    "written_utc": "2026-12-12T20:15:33.190Z", "last_present_utc": "2026-12-12T20:15:33.180Z",
}
STARTED = probe.utc(GOOD["started_utc"])

HOSTILE = [True, False, None, 0, -1, 1.5, 2 ** 53, 2 ** 53 + 1, 2 ** 64, -2 ** 70, 1e9, 1e9 + 1,
           -1e9, 1e300, "5", [], {}, [1], "works", "WORKS", "", "x" * 2000, "\u00f6\u4e2d",
           "2026-02-29T00:00:00Z", "2024-02-29T23:59:59.5Z", "2026-13-01T00:00:00Z",
           "2026-12-12T24:00:00Z", "2026-12-12T20:15:30.Z", "2026-12-12T20:15:30.1234567890Z",
           "2026-12-12 20:15:30Z", "\u0662026-12-12T20:15:30Z", "0000-01-01T00:00:00Z",
           "9999-12-31T23:59:59.999999999Z", "1970-01-01T00:00:00Z", "shutdown", "d3d12",
           "running_on", "not_working", "bench"]

UTC_TEXTS = [s for s in HOSTILE if isinstance(s, str)] + [
    GOOD["started_utc"], "2026-12-12T20:15:30Z", "2026-12-12T20:15:30.0Z", "1969-12-31T23:59:59.999Z",
    "2100-02-29T00:00:00Z", "2000-02-29T00:00:00Z", "2026-04-31T00:00:00Z", "2026-12-12T20:60:00Z",
    "2026-12-12T20:15:60Z", "2026-12-12t20:15:30Z", "2026-12-12T20:15:30z", " 2026-12-12T20:15:30Z",
    "2026-12-12T20:15:30Z ", "2026-12-12T20:15:30Z\n", "+026-12-12T20:15:30Z", "2026-1-12T20:15:30Z"]


def _answer(req):
    op = req["op"]
    if op == "utc":
        return probe.utc(req.get("text"))
    if op == "parse":
        return probe.parse(req["text"])
    if op == "read":
        return probe.read(req["folder"], since=req.get("since"), pid=req.get("pid"))
    if op == "state":
        return probe.state(req["d"], req.get("route", ""), now=req.get("now"))
    if op == "user_answer":
        got = probe.user_answer(req.get("d"))
        return None if got is None else list(got)
    if op == "feed_techniques":
        return probe.feed_techniques(req["d"])
    if op == "vram_line":
        return probe.vram_line(req["d"])
    if op == "vram_tight":
        return probe.vram_tight(req["d"])
    if op == "report_lines":
        return probe.report_lines(probe.parse(req["text"]))
    raise KeyError(op)


def py_answer(req: dict):
    try:
        return {"ok": _answer(req)}
    except Exception as e:
        return err(e)


def _texts():
    yield json.dumps(GOOD)
    yield json.dumps(GOOD, indent=2)
    yield "\ufeff" + json.dumps(GOOD)
    yield json.dumps(GOOD)[:-1]
    yield json.dumps(GOOD)[: len(json.dumps(GOOD)) // 2]
    for v in ("", "null", "[]", "1", '"dlss5-probe"', "{}", '{"probe": "dlss5-probe"}',
              '{"probe": "DLSS5-probe"}', '{"probe": 1}', '{"probe": "dlss5-probe", "presents": NaN}',
              '{"probe": "dlss5-probe", "frame_ms_avg": Infinity, "presents": -Infinity}',
              '{"probe": "dlss5-probe", "exe": "\\ud800x", "user_note": "a\\udc00"}',
              '{"probe": "dlss5-probe", "exe": "\\ud83d\\ude00 ok"}',
              '{"probe": "dlss5-probe", "presents": 1, "presents": 2}',
              '{"probe": "dlss5-probe", "presents": 1.0, "pid": 1e3}',
              '{"probe": "dlss5-probe", "presents": 99999999999999999999999999}',
              '{"probe": "dlss5-probe", "back_buffer": [1920, 1080]}',
              '{"probe": "dlss5-probe", "back_buffer": {"width": true, "height": 1080.0, "format_name": null}}',
              '{"probe": "dlss5-probe", "techniques_enabled": "DLSS5_Feed.fx:DLSS5_Feed"}',
              '{"probe": "dlss5-probe", "techniques_enabled": [1, null, "a:b", ["x"], "\\ud800"]}',
              '{"probe": "dlss5-probe", "user_verdict": "works"}',
              '{"probe": "dlss5-probe", "user_verdict_utc": "2026-12-12T20:15:30Z", "user_note": "n"}',
              '{"probe": "dlss5-probe", "user_verdict": "works", "user_verdict_utc": "yesterday"}',
              "[" * 120 + "]" * 120, '{"probe": "dlss5-probe", "x": ' + "[" * 300 + "]" * 300 + "}",
              '{"probe": "dlss5-probe"} trailing', '{"probe": "dlss5-probe",}'):
        yield v
    yield json.dumps(dict(GOOD, techniques_enabled=[f"E{i}.fx:T{i}" for i in range(100)]))
    rnd = random.Random(7)
    keys = list(GOOD) + ["back_buffer"]
    for _ in range(400):
        d = dict(GOOD)
        for k in rnd.sample(keys, rnd.randint(1, 6)):
            if rnd.random() < 0.2:
                d.pop(k, None)
            else:
                d[k] = rnd.choice(HOSTILE)
        yield json.dumps(d)


def _states():
    base = probe.parse(json.dumps(GOOD))
    rnd = random.Random(3)
    yield base
    yield {}
    for presents in (None, 0, 1):
        for ef in (None, 0, 5):
            for techs in (None, [], ["SMAA.fx:SMAA"], ["dlss5_feed.FX:x"], ["DLSS5_AIO_Feed.fx:y"],
                          ["Uplift.fx:z"], ["UPLIFT.FX:"], ["xDLSS5_Feed.fx:a"], ["\u0130plift.fx:"]):
                d = dict(base)
                for k, v in (("presents", presents), ("effect_frames", ef), ("techniques_enabled", techs)):
                    if v is None:
                        d.pop(k, None)
                    else:
                        d[k] = v
                yield d
    for _ in range(60):
        d = dict(base)
        d["reason"] = rnd.choice(["tick", "shutdown", "init"])
        if rnd.random() < 0.3:
            d.pop("last_present_utc")
        yield d


def requests(base: Path, games: list[Path]):
    for t in UTC_TEXTS + [None, 5, 1.5]:
        yield {"op": "utc", "text": t}
    for t in _texts():
        yield {"op": "parse", "text": t}
        yield {"op": "report_lines", "text": t}
    # the report's excerpt: long and odd technique names, a partial back
    # buffer, control characters, floats that print in Python's own way
    for extra in ({"techniques_enabled": ["T%d.fx:x\n\ty" % i + "w" * (i * 9) for i in range(20)]},
                  {"techniques_enabled": [""] * 9}, {"techniques_enabled": []},
                  {"back_buffer": {"width": 1920}}, {"back_buffer": {"format_name": "a\u0001b", "format": 28}},
                  {"back_buffer": {}}, {"frame_ms_avg": 1e-7, "frame_ms_avg_2s": 16.0, "effects_cost_ms": 0.1 + 0.2},
                  {"frame_ms_avg": 123456789.5, "user_note": "secret", "exe": "C:\\Users\\me\\g.exe"},
                  {"bench_state": "done", "api": "d3d12", "reason": "\u00e9\x7f"}):
        yield {"op": "report_lines", "text": json.dumps(dict(GOOD, **extra))}
    # read(): files on disk, the launch tie and the size cap
    cases = {
        "good": json.dumps(GOOD).encode(),
        "crlf": json.dumps(GOOD, indent=2).replace("\n", "\r\n").encode(),
        "bom": b"\xef\xbb\xbf" + json.dumps(GOOD).encode(),
        "latin": json.dumps(dict(GOOD, user_note="caf\u00e9"), ensure_ascii=False).encode("latin-1"),
        "utf16": json.dumps(GOOD).encode("utf-16"),
        "nostart": json.dumps({k: v for k, v in GOOD.items() if k != "started_utc"}).encode(),
        "badstart": json.dumps(dict(GOOD, started_utc="2026-12-12")).encode(),
        "big": json.dumps(dict(GOOD, pad="x" * (probe.MAX_BYTES - 1000))).encode(),
        "huge": json.dumps(dict(GOOD, pad="x" * probe.MAX_BYTES)).encode(),
        "empty": b"",
    }
    for name, data in cases.items():
        d = base / name
        d.mkdir(parents=True, exist_ok=True)
        (d / probe.HEARTBEAT).write_bytes(data)
    (base / "dir" / probe.HEARTBEAT).mkdir(parents=True, exist_ok=True)
    (base / "none").mkdir(exist_ok=True)
    for name in list(cases) + ["dir", "none", "missing"]:
        for since in (None, STARTED - 2.0, STARTED - 1.0, STARTED + 1.9, STARTED + 2.0, STARTED + 2.1, 0.0):
            yield {"op": "read", "folder": str(base / name), "since": since}
        for pid in (8900, 8901):
            yield {"op": "read", "folder": str(base / name), "pid": pid}
    for g in games:
        yield {"op": "read", "folder": str(g)}
    now0 = probe.utc(GOOD["last_present_utc"])
    for d in _states():
        for route in ("", "feeder", "native", "standalone", "uplift"):
            yield {"op": "state", "d": d, "route": route}
        for dt in (0.0, 4.9, 5.0, 5.1, -3.0, 1e6):
            yield {"op": "state", "d": d, "route": "feeder", "now": now0 + dt}
        yield {"op": "feed_techniques", "d": d}
    for d in (None, {}, {"user_verdict": "works"}, {"user_verdict": "not_working", "user_note": "x"},
              {"user_verdict": "maybe"}, {"user_verdict": "works", "user_note": ""}):
        yield {"op": "user_answer", "d": d}
    for t in list(_texts())[:200]:
        got = probe.parse(t)
        if got is not None:
            yield {"op": "user_answer", "d": got}
    for u in (None, 0, 1, 256, 768, 6963, 7372, 7373, 7400, 8192, 9000, 9216):
        for b in (None, 0, 1, 1024, 8192, 10240, 12288, 24576):
            d = {k: v for k, v in (("vram_used_mb", u), ("vram_budget_mb", b)) if v is not None}
            yield {"op": "vram_line", "d": d}
            yield {"op": "vram_tight", "d": d}
