r"""core/benchmark.py against the port: the probe's result file read as a
foreign writer's (every key, range and type; stale, future, another exe,
garbage, a file too big or not UTF-8), the request file, state() over real
folders with and without a waiting request, the request write itself, and
the frame-rate summary, the shared fields and the autotune sample.

Every answer is json.dumps of the result.
"""
from __future__ import annotations

import json
from pathlib import Path

from core import benchmark as B

NOW = 1765600000


def _answer(req):
    op = req["op"]
    if op == "parse":
        return list(B.parse(req["text"], req.get("now", 0), req.get("since"), req.get("exe", "")))
    if op == "parse_request":
        r = B.parse_request(req["text"])
        return list(r) if r else None
    if op == "folder_of":
        return str(B.folder_of(req["game_dir"], req.get("exe")))
    if op == "state":
        return list(B.state(req["game_dir"], req.get("exe"), req.get("since"), req.get("now")))
    if op == "read":
        return B.read(req["game_dir"], req.get("exe"), req.get("since"), req.get("now"))
    if op == "request":
        t = B.request(req["game_dir"], req.get("exe"), req.get("seconds", B.DEFAULT_SECONDS), req.get("now"))
        folder = B.folder_of(req["game_dir"], req.get("exe"))
        p = folder / B.REQUEST
        body = p.read_text(encoding="utf-8") if p.is_file() else ""
        return [t, body, (folder / (B.REQUEST + ".tmp")).exists()]
    if op == "request_msg":
        try:
            B.request(req["game_dir"], req.get("exe"), req.get("seconds", 60), 1)
        except (B.BenchError, ValueError) as e:
            return str(e)
        return None
    if op == "cancel":
        if req.get("seed"):
            (B.folder_of(req["game_dir"], req.get("exe")) / B.REQUEST).write_text("{}")
        return B.cancel(req["game_dir"], req.get("exe"))
    if op == "summary":
        return B.summary(_j(req.get("result")))
    if op == "share_fields":
        return B.share_fields(_j(req.get("result")))
    if op == "measured":
        return B.measured(_j(req.get("result")), req.get("route", ""))
    if op == "available":
        return B.available(req.get("route"))
    if op == "probe_failed":
        return B.probe_failed(req.get("heart"), req.get("since"))
    raise KeyError(op)


def _j(t):
    if t is None:
        return None
    try:
        return json.loads(t)
    except (ValueError, RecursionError):
        return None


def py_answer(req):
    try:
        return {"ok": json.dumps(_answer(req))}
    except Exception as e:      # an uncaught exception is an answer too
        return {"err": type(e).__name__}


def _good(**kw):
    d = {"probe": "dlss5-probe", "probe_version": "0.4.0", "utc": NOW - 30, "api": "d3d11",
         "width": 1920, "height": 1080, "seconds": 60,
         "on": {"frames": 3480, "avg_ms": 17.2, "p1_low_ms": 24.1},
         "off": {"frames": 4320, "avg_ms": 13.9, "p1_low_ms": 19.0},
         "feed_technique": "DLSS5_AIO_Feed.fx:DLSS5_AIO_Feed", "exe": "Game.exe", "work_area": 75}
    for k, v in kw.items():
        if v is KeyError:
            d.pop(k, None)
        else:
            d[k] = v
    return json.dumps(d)


SIDES = [None, {}, [], "x", {"frames": 30, "avg_ms": 0.1}, {"frames": 29, "avg_ms": 10},
         {"frames": 10 ** 8, "avg_ms": 2000}, {"frames": 10 ** 8 + 1, "avg_ms": 10},
         {"frames": 100, "avg_ms": 0.09}, {"frames": 100, "avg_ms": 2000.0001},
         {"frames": 100.0, "avg_ms": 16}, {"frames": 100.5, "avg_ms": 16}, {"frames": True, "avg_ms": 16},
         {"frames": 100, "avg_ms": "16"}, {"frames": 100, "avg_ms": 16, "p1_low_ms": 15.99},
         {"frames": 100, "avg_ms": 16, "p1_low_ms": 16}, {"frames": 100, "avg_ms": 16.0004, "p1_low_ms": 16},
         {"frames": 100, "avg_ms": 1.23456789, "p1_low_ms": 2.0005}, {"frames": 100, "avg_ms": 3, "p1_low_ms": True},
         {"frames": 100, "avg_ms": 16, "p1_low_ms": 9999}, {"frames": 2 ** 70, "avg_ms": 16}]


def texts():
    out = [_good(), _good(utc=NOW + 5), _good(utc=NOW + 6), _good(utc=NOW - 30 * 86400),
           _good(utc=NOW - 30 * 86400 - 1), _good(utc=0), _good(utc=-1), _good(utc=2 ** 33),
           _good(utc=2 ** 53 + 1), _good(utc=1.5e9 + 0.75), _good(utc=True), _good(utc="1"),
           _good(utc=KeyError), _good(probe="dlss5-probe "), _good(probe=KeyError), _good(probe_version="0.4"),
           _good(probe_version="1.2.3.4"), _good(probe_version="1.2.3.4.5"), _good(probe_version="1000.1"),
           _good(probe_version="v0.4.0"), _good(probe_version="0.4.0\n"), _good(probe_version=4),
           _good(api="D3D11"), _good(api="vulkan"), _good(api=3), _good(api=KeyError),
           _good(width=319), _good(width=320, height=240), _good(width=16385), _good(height=1080.0),
           _good(height=1080.5), _good(seconds=9), _good(seconds=300), _good(seconds=301), _good(seconds=60.0),
           _good(feed_technique="a" * 80), _good(feed_technique="a" * 81), _good(feed_technique=""),
           _good(feed_technique="bad<tag>"), _good(feed_technique=None),
           _good(exe="game.EXE"), _good(exe="Other.exe"), _good(exe="a.ex"), _good(exe=".exe"),
           _good(exe="x.exe"), _good(exe="dir/game.exe"), _good(exe="g\tame.exe"), _good(exe="g" * 117 + ".exe"),
           _good(exe="g" * 116 + ".exe"), _good(exe="\u00f6.exe"), _good(exe=5), _good(exe=KeyError),
           _good(work_area=24), _good(work_area=25), _good(work_area=100), _good(work_area=101),
           _good(work_area=75.0), _good(work_area="75"),
           "", " ", "null", "[]", '"x"', "{}", "nan", "[" * 50000, "\ufeff" + _good(), "\ufeff\ufeff" + _good(),
           _good() + "x", '{"probe": "dlss5-probe", "probe_version": "1.0", "utc": NaN}',
           '{"probe": "dlss5-probe", "probe_version": "1.0", "utc": 1e400}',
           " " * (B.MAX_BYTES + 1), _good(pad="x" * (B.MAX_BYTES - 600)), _good(pad="x" * B.MAX_BYTES),
           _good(pad="\u00f6" * 40000)]
    for on in SIDES:
        out.append(_good(on=on))
        out.append(_good(off=on))
    out.append(_good(on={"frames": 100, "avg_ms": 13.9}, off={"frames": 100, "avg_ms": 13.9}))
    out.append(_good(on={"frames": 100, "avg_ms": 13.0}, off={"frames": 100, "avg_ms": 13.9}))
    out.append(_good(on={"frames": 100, "avg_ms": 0.5}, off={"frames": 100, "avg_ms": 0.7}))
    return out


REQS = ["", "{}", "null", '{"seconds": 60, "utc": 1765599990}', '{"seconds": 9, "utc": 1765599990}',
        '{"seconds": 300, "utc": 1765599990.0}', '{"seconds": 60.5, "utc": 1765599990}',
        '{"seconds": 60, "utc": -1}', '{"seconds": 60, "utc": 8589934592}', '{"seconds": 60, "utc": 8589934593}',
        '{"seconds": true, "utc": 5}', '{"utc": 5}', '\ufeff{"seconds": 10, "utc": 5}', "[" * 50000]


def requests(base: Path, games: list[Path]):
    base = Path(base)
    for t in texts():
        for now in (NOW, NOW + 10):
            for since in (None, NOW - 40, NOW - 20, NOW - 35):
                for exe in ("", "game.exe", "OTHER.exe"):
                    yield {"op": "parse", "text": t, "now": now, "since": since, "exe": exe}
    for t in REQS:
        yield {"op": "parse_request", "text": t}
    for gd, exe in (("C:/g", None), ("C:/g", "C:/g/bin/x.exe"), ("C:/g/", ""), ("C:\\g\\a", "D:/h/y.exe")):
        yield {"op": "folder_of", "game_dir": gd, "exe": exe}
    # state() over folders: a result (or none, or bytes that are not UTF-8,
    # or too many bytes), a request (or none), several clocks
    results = [None, _good(), _good(utc=NOW - 3000), _good(exe="Other.exe"), "garbage", b"\xff\xfe{}",
               b" " * (B.MAX_BYTES + 1), _good(on=None)]
    reqs = [None, '{"seconds": 60, "utc": %d}' % (NOW - 10), '{"seconds": 60, "utc": %d}' % (NOW - 5000),
            "broken"]
    i = 0
    for res in results:
        for rq in reqs:
            d = base / f"case{i}"
            i += 1
            (d / "bin").mkdir(parents=True)
            for folder in (d, d / "bin"):
                if res is not None:
                    data = res if isinstance(res, bytes) else res.encode("utf-8")
                    (folder / B.RESULT).write_bytes(data)
                if rq is not None:
                    (folder / B.REQUEST).write_text(rq, encoding="utf-8")
            for now in (NOW, NOW + 60 + B.LOST_AFTER - 10, NOW + 60 + B.LOST_AFTER + 10, NOW + 40 * 86400):
                for since in (None, NOW - 100, NOW - 20):
                    for exe in (None, str(d / "bin" / "game.exe"), str(d / "bin" / "GAME.EXE")):
                        yield {"op": "state", "game_dir": str(d), "exe": exe, "since": since, "now": now}
                    yield {"op": "read", "game_dir": str(d), "since": since, "now": now}
    d = base / "dir-as-file"
    (d / B.RESULT).mkdir(parents=True)
    (d / B.REQUEST).mkdir(parents=True)
    yield {"op": "state", "game_dir": str(d), "now": NOW}
    # the request itself, and a folder that cannot be written
    for k, sec in enumerate((60, 10, 300, 9, 301, 0)):
        d = base / f"req{k}"
        d.mkdir()
        yield {"op": "request", "game_dir": str(d), "seconds": sec, "now": NOW + k}
        yield {"op": "cancel", "game_dir": str(d), "seed": True}
        yield {"op": "cancel", "game_dir": str(d)}
    d = base / "req-exe" / "bin"
    d.mkdir(parents=True)
    yield {"op": "request", "game_dir": str(base / "req-exe"), "exe": str(d / "g.exe"), "seconds": 60, "now": NOW}
    yield {"op": "state", "game_dir": str(base / "req-exe"), "exe": str(d / "g.exe"), "now": NOW + 1}
    yield {"op": "request", "game_dir": str(base / "missing" / "deeper"), "seconds": 60, "now": NOW}
    yield {"op": "request_msg", "game_dir": str(base / "missing" / "deeper"), "seconds": 60}
    yield {"op": "request_msg", "game_dir": str(base), "seconds": 5}
    # summary / share_fields / measured over parsed and hand-made results
    for t in texts()[:80] + [_good(on=s) for s in SIDES]:
        st, res, _ = B.parse(t, NOW, None, "")
        for r in (json.dumps(res), t):
            yield {"op": "summary", "result": r}
            yield {"op": "share_fields", "result": r}
            for route in ("optiscaler", "", "feeder"):
                yield {"op": "measured", "result": r, "route": route}
    for r in ("null", "[]", "{}", '{"on": {"frames": 30, "avg_ms": 5}, "off": {"frames": 30, "avg_ms": 5}}',
              '{"on": {"frames": 30, "avg_ms": 5}, "off": {"frames": 30, "avg_ms": 6}, "width": 1920}',
              '{"on": {"frames": 30, "avg_ms": 33.333}, "off": {"frames": 30, "avg_ms": 16.667},'
              ' "width": 1920, "height": 1080, "api": "d3d12", "seconds": 60, "work_area": 25}'):
        yield {"op": "summary", "result": r}
        yield {"op": "share_fields", "result": r}
        yield {"op": "measured", "result": r, "route": "feeder"}
    # which routes a benchmark measures, and the probe's own "failed"
    for route in ("feeder", "standalone", "renodx", "native", "uplift", "optiscaler", "amd", "bridge",
                  "remix", "", "Feeder", "feeder ", None, 1, ["feeder"]):
        yield {"op": "available", "route": route}
    w = "2025-12-13T04:26:50.000Z"            # NOW + 10 as the probe writes it
    for heart in (None, "x", [], {}, {"bench_state": "failed"},
                  {"bench_state": "failed", "written_utc": w},
                  {"bench_state": "failed", "written_utc": w, "bench_msg": "effects did not run in the effects-on half"},
                  {"bench_state": "failed", "written_utc": w, "bench_msg": "   "},
                  {"bench_state": "failed", "written_utc": w, "bench_msg": 7},
                  {"bench_state": "failed", "written_utc": "2025-12-13T04:26:50Z", "bench_msg": "x"},
                  {"bench_state": "failed", "written_utc": "yesterday", "bench_msg": "x"},
                  {"bench_state": "failed", "written_utc": 1765600010, "bench_msg": "x"},
                  {"bench_state": "done", "written_utc": w, "bench_msg": "x"},
                  {"bench_state": "running_on", "written_utc": w}):
        for since in (None, NOW, NOW + 7, NOW + 7.5, NOW + 8, NOW + 20, True, "1765600000", NOW - 100):
            yield {"op": "probe_failed", "heart": heart, "since": since}
