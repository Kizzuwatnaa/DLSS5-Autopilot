r"""core/diagnose (layer, helper, process, live, evidence, routes, body,
chain) against the port.

The decisive questions are the 185 recorded reports: each is rebuilt into a
folder the way _tools/verdict_check.py rebuilds it (replay_report.build and
its machine() patches), and the whole diagnosis - verdict, every finding
with its detail, in order, ran/never_ran/route, and the report's answered()
text - is compared. Below that, every module's functions get their own
questions: the reports' log blocks whole and cut, plus hostile text and
files (truncated, empty, huge, non-UTF-8, BOM, UTF-16, CRLF) and record
values of the wrong JSON type.

What the Python reads from the machine is patched exactly where the replay
patches it, and the probe gets the same answers in "machine".
"""
from __future__ import annotations

import contextlib
import itertools
import json
import os
import sys
import time
from pathlib import Path
from unittest.mock import patch

from core import diagnose
from core.diagnose import model, layer, evidence, process, helper, live

HERE = Path(__file__).resolve().parent.parent
REPORTS = HERE / "reports"
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import replay_report  # noqa: E402


# ------------------------------------------------------------------ corpus

_CORPUS = None


def corpus():
    """[(issue, text, blocks)] for every recorded report."""
    global _CORPUS
    if _CORPUS is None:
        out = []
        for p in sorted(REPORTS.glob("*.txt")):
            text = p.read_text(encoding="utf8", errors="replace").replace("\r\n", "\n")
            out.append((p.stem.lstrip("0") or p.stem, text, replay_report._blocks(text)))
        _CORPUS = out
    return _CORPUS


def texts(key: str):
    """Every report's block under `key`."""
    return [b[key] for _, _, b in corpus() if b.get(key)]


HOSTILE = ["", "\n", "\r\n\r\n", "\ufeff", "\x00\x00", "x" * 5000, "\u0661\u0662:\u0663\u0664:\u0665\u0666.\u0667\u0668\u0669",
           "line\rwith\rcr", "a\u2028b\u0085c", "\u0130\u0131\u017f\u212a"]


# --------------------------------------------------------------- machine

def machine(base: Path, **over) -> dict:
    m = {
        "standalone_log": str(base / "_machine" / "standalone-dlssnr.log"),
        "layer": [True, True],
        "user_data_roots": [],
        "name_clash": None,
        "reaches_elevated": False,
        "start_flags": "",
        "elevated": False,
        "driver": "621.40",
        "record": str(base / "_machine" / "sightings.json"),
        "installs": [],
        "crash": None,
        "now": 1767225600.0,
    }
    m.update(over)
    return m


@contextlib.contextmanager
def patched(m: dict | None):
    if not m:
        yield
        return
    from core import gpu as _gpu, watch as _watch, vulkan as _vk, wincrash as _wc, prefs as _prefs
    from core.diagnose import chain as _chain

    def clash():
        if m["name_clash"] == "!err":
            raise OSError("x")
        return Path(m["name_clash"]) if m["name_clash"] else None

    def crash(exe, since=0.0, *a, **k):
        c = m.get("crash")
        return _wc.Crash(**c) if c else None

    with contextlib.ExitStack() as st:
        st.enter_context(patch.object(model, "STANDALONE_LOG", Path(m["standalone_log"])))
        st.enter_context(patch.object(model, "_layer_state", lambda man: tuple(m["layer"])))
        st.enter_context(patch.object(model, "_user_data_roots",
                                      lambda: [Path(x) for x in m["user_data_roots"]]))
        st.enter_context(patch.object(_vk, "name_clash", clash))
        st.enter_context(patch.object(_vk, "reaches_elevated", lambda x64: m["reaches_elevated"]))
        st.enter_context(patch.object(_wc, "start_flags", lambda exe: m["start_flags"]))
        st.enter_context(patch.object(_wc, "elevated", lambda: m["elevated"]))
        st.enter_context(patch.object(_wc, "last_crash", crash))
        st.enter_context(patch.object(_gpu, "driver_version", lambda: m["driver"]))
        st.enter_context(patch.object(_watch, "RECORD", Path(m["record"])))
        def inspect(*a, **k):
            if m.get("inspect_err"):
                raise OSError("x")
            out = []
            for x in m.get("sightings") or []:
                pr, lo = x.get("proc", {}), x.get("loaded", {})
                out.append(_watch.Sighting(
                    proc=_watch.Proc(pr.get("pid", 1), pr.get("ppid", 0), pr.get("name", ""), pr.get("path", "")),
                    loaded=_watch.Loaded(lo.get("pid", 1), lo.get("exe", ""), list(lo.get("paths", [])),
                                         lo.get("refused", "")),
                    ours=list(x.get("ours", [])), elsewhere=list(x.get("elsewhere", [])),
                    missing=list(x.get("missing", [])), graphics=list(x.get("graphics", []))))
            return out
        st.enter_context(patch.object(_watch, "inspect", inspect))
        st.enter_context(patch.object(time, "time", lambda: m["now"]))
        st.enter_context(patch.object(_prefs, "installs", lambda: list(m["installs"])))
        if "other_standalone" in m:
            st.enter_context(patch.object(_chain, "_other_standalone",
                                          lambda _d: list(m["other_standalone"])))
        yield


# ------------------------------------------------------------- reports

def rep_in(r: dict | None) -> "model.Report":
    r = r or {}
    rep = model.Report()
    for k in ("ran", "verdict", "route", "log_time", "never_ran", "no_record"):
        if k in r:
            setattr(rep, k, r[k])
    rep.findings = [model.Finding(*f) for f in r.get("findings", [])]
    return rep


def rep_out(rep) -> dict:
    # The port's Report.route is a str: a record whose "path" is not one
    # (5) is carried as str() of it (PORTING.md Divergences).
    route = rep.route if isinstance(rep.route, str) else str(rep.route)
    return {"ran": bool(rep.ran), "verdict": rep.verdict, "route": route,
            "log_time": rep.log_time, "never_ran": bool(getattr(rep, "never_ran", False)),
            "no_record": bool(getattr(rep, "no_record", False)),
            "findings": [[f.level, f.title, f.detail] for f in rep.findings]}


REPS = [
    {},
    {"verdict": "Working.", "findings": [["bad", "Another DLSS hook was loaded beside", ""],
                                         ["bad", "Another DLSS tool's add-on x", "d"],
                                         ["ok", "ReShade loaded add-on: DLSS 5 Bridge 1.4", ""]]},
    {"verdict": "Inconclusive - the feed did not get far enough to tell.",
     "findings": [["ok", "ReShade loaded add-on: DLSS 5 Feed 0.15.1", ""],
                  ["ok", "ReShade loaded add-on: Standalone DLSS-NR + SR 2.2", ""]]},
    {"verdict": "Add-ons loaded and the switch is on.  "},
    {"verdict": "Not started since the install.", "route": "feeder", "ran": True},
]


def _man(d: dict | str) -> str:
    return d if isinstance(d, str) else json.dumps(d)


MANS = [
    {}, {"dxvk": True}, {"proxy": "(vulkan layer)"}, {"proxy": "dxgi.dll"}, {"dxvk": 0},
    {"bitness": 32}, {"bitness": 32.0}, {"bitness": "32"}, {"bitness": True},
    {"dxvk": True, "files": ["dxgi.dll", "d3d11.dll", "bin/win64/dxgi.dll", "bin\\d3d9.dll",
                             "host64/dxgi.dll", "BIN/D3D9.DLL", "bin/d3d9.dll", 5, None,
                             "reshade-shaders/x.fx", "d3d8.dll"]},
    {"dxvk": True, "files": "dxgi.dll"}, {"dxvk": True, "files": 7}, {"dxvk": True, "files": {"dxgi.dll": 1}},
    {"dxvk": True, "files": None}, {"dxvk": "yes", "proxy": "(vulkan layer)", "files": []},
    "[1, 2]", "null", '{"dxvk": NaN, "files": ["d3d9.dll"]}',
    {"files": ["dxgi.dll", "dlss5-feed.addon64", "nvngx_dlssnr.dll", "dlss5-bridge.addon64",
               "renodx-dlss5.addon64", "host64/dlss5-feed.addon64", "bin/d3d9.dll"],
     "proxy": "dxgi.dll"},
]


# ---------------------------------------------------------------- py side

def _call(op: str, req: dict):
    mod, f = op.split(".", 1)
    t = req.get("text", "")
    if mod == "layer":
        man = json.loads(req["man"]) if "man" in req else None
        if f == "through_layer":
            return layer._through_layer(man)
        if f == "addon_in":
            return layer._addon_in(json.loads(req["names"]))
        if f == "layer_clash":
            r = layer._layer_clash(man)
            return None if r is None else str(r)
        if f == "layer_detail":
            return layer._layer_detail(req["loaded"], req["missing"], man, req["tense"])
        if f == "dxvk_files":
            return layer._dxvk_files(man)
    if mod == "helper":
        h = req.get("htext", "")
        if f == "session":
            return helper._helper_session(t)
        if f == "excerpt":
            return helper._helper_excerpt(t, req.get("n", 14))
        if f == "verdict":
            rep = rep_in(req.get("rep"))
            return [helper._helper_verdict(rep, h), rep_out(rep)]
        if f == "clock":
            return helper._clock(t)
        if f == "same_launch":
            return helper._helper_same_launch(t, h, Path(req["feed"]), Path(req["host"]))
        if f == "fed":
            rep = rep_in(req.get("rep"))
            return [helper._fed_the_helper(rep, t, h, req.get("stale", False)), rep_out(rep)]
    if mod == "process":
        if f == "older":
            return process._sighting_is_older_than_the_last_launch(Path(req["dir"]), json.loads(req["at"]))
        if f == "loaded_note":
            rep = rep_in(req.get("rep"))
            process._loaded_note(Path(req["dir"]), json.loads(req["man"]), rep)
            return rep_out(rep)
        if f == "route_owns":
            return process._route_owns(req["name"], req["route"])
        if f == "foreign_hooks":
            return process._foreign_hooks(req["loaded"], req["route"])
        if f == "name_foreign_hooks":
            rep = rep_in(req.get("rep"))
            return rep_out(process._name_foreign_hooks(rep, req["foreign"]))
    if mod == "live":
        if f == "bridge_text":
            return live._bridge_text(Path(req["path"]), req.get("head", 65_536), req.get("tail", 1_000_000))
        if f == "session":
            return live._bridge_session(t)
        if f == "read_bridge":
            r = live.read_bridge(t)
            return None if r is None else _run_json(r)
        if f == "drop_carried":
            return live._drop_carried(t)
        if f == "own":
            return live._own(t)
        if f == "quote":
            return live._quote(t, req.get("width", 160))
        if f == "tied":
            return live._tied(t, req["rtext"])
        if f == "bridge_run":
            r = live.bridge_run(Path(req["dir"]), req["rtext"])
            return None if r is None else _run_json(r)
        if f == "verdict":
            rep = rep_in(req.get("rep"))
            run = live.BridgeRun(**req["run"])
            return [live._bridge_verdict(rep, run, req["panel"], req["rtext"], req.get("synthetic", False)),
                    rep_out(rep)]
        if f == "excerpt":
            return live._bridge_excerpt(t, req.get("n", 6), req.get("budget", 900), req.get("width", 200))
    if mod == "evidence":
        if f == "strip_ngx":
            return evidence._strip_ngx(t)
        if f == "upstream_named":
            return evidence._upstream_named(t)
        if f == "standalone_named":
            return evidence._standalone_named(t)
        if f == "area":
            return str(evidence._area(t))
        if f == "biggest":
            return evidence._biggest(req["sizes"])
        if f == "near":
            return evidence._near(req["a"], req["b"], req.get("tol", 0.10))
        if f == "tail":
            return evidence._tail(Path(req["path"]), req.get("limit", evidence.TAIL_FEED))
        if f == "last_session":
            return evidence._last_session(t)
        if f == "last_feed_session":
            return evidence._last_feed_session(t)
        if f == "attached":
            return evidence._attached(t)
        if f == "reshade_died_early":
            return evidence._reshade_died_early(t)
        if f == "nrpre_picks":
            return sorted(evidence._nrpre_picks(req["lines"]))
        if f == "same_launch":
            return evidence._same_launch(Path(req["a"]), Path(req["b"]), req.get("tol", 300.0))
        if f == "fault_chain":
            return evidence._fault_chain(t, req["kind"]) if req.get("kind") else evidence._fault_chain(t)
        if f == "in_":
            return evidence._in(t, tuple(req["group"]))
        if f == "family":
            return evidence._family(t)
        if f == "installed_at":
            return evidence._installed_at(Path(req["dir"]))
        if f == "manifest_file":
            r = evidence._manifest_file(Path(req["dir"]))
            return None if r is None else str(r)
        if f == "manifest":
            return json.dumps(evidence._manifest(Path(req["dir"])))
        return _evidence2(f, req, t)
    if mod == "routes":
        return _routes(f, req)
    if mod == "body":
        return _body(f, req)
    if mod == "chain":
        return _chain(f, req)
    raise KeyError(op)


def _evidence2(f: str, req: dict, t: str):
    E = evidence
    if f in ("live_evidence", "remembered", "opti_sighting", "wrong_api", "starter", "not_drawing",
             "layer_gone", "stale_install", "addon_switch", "crash_verdict", "net_stop",
             "shader_failures", "no_log_written", "layer_not_reached"):
        man = json.loads(req["man"]) if "man" in req else {}
        if not isinstance(man, dict):
            raise AttributeError("man")
        rep = rep_in(req.get("rep"))
        d = Path(req.get("dir") or ".")
        gr = json.loads(req["graphics"]) if req.get("graphics") is not None else None
        if f == "live_evidence":
            r = E._live_evidence(d, man, rep)
        elif f == "remembered":
            r = E._remembered_evidence(d, man, rep, json.loads(req["seen"]))
        elif f == "opti_sighting":
            r = E._opti_sighting(d, man, rep, req.get("logging_on", False))
        elif f == "wrong_api":
            r = E._wrong_api_verdict(d, man, rep, req["running"], req["app"], graphics=gr, when=req["when"])
        elif f == "starter":
            r = E._starter_verdict(d, man, rep, req["running"], req["when"], json.loads(req["modules"]), gr)
        elif f == "not_drawing":
            r = E._not_drawing_yet(man, rep, req["running"], req["when"], json.loads(req["modules"]), gr)
        elif f == "layer_gone":
            r = E._layer_gone(man)
            r = None if r is None else list(r)
        elif f == "stale_install":
            r = E._stale_install(rep, man)
        elif f == "addon_switch":
            r = E._addon_switch(d, rep)
        elif f == "crash_verdict":
            r = E._crash_verdict(rep, t)
        elif f == "net_stop":
            r = E._net_stop(rep, t)
        elif f == "shader_failures":
            r = E._shader_failures(t, req["tech"], rep)
        elif f == "no_log_written":
            r = E._no_log_written(rep, req["running"], req["when"], req["ours"], req["app"])
        else:
            r = E._layer_not_reached(rep, req["running"], req["when"], req["app"])
        return [r, rep_out(rep)]
    man = json.loads(req["man"]) if "man" in req else None
    if man is not None and not isinstance(man, dict):
        raise AttributeError("man")
    if f == "not_ngx_runtimes":
        return E._not_ngx_runtimes(json.loads(req["paths"]))
    if f == "same_dir":
        return E._same_dir(req["a"], req["b"])
    if f == "relpath":
        return os.path.relpath(req["a"], req["b"])
    if f == "commonpath":
        return os.path.commonpath(req["paths"])
    if f == "loaded_block":
        return E._loaded_block(Path(req["dir"]))
    if f == "process_says_not_dxgi":
        return E._process_says_not_dxgi(man, json.loads(req["graphics"]) if req.get("graphics") is not None else None)
    if f == "engine_says_not_dxgi":
        r = E._engine_says_not_dxgi(Path(req["dir"]), man)
        return None if r is None else list(r)
    if f == "launcher_installed":
        return E._launcher_installed(None, t)
    if f == "route_from_files":
        return E._route_from_files(Path(req["dir"]))
    if f == "anything_of_ours":
        return E._anything_of_ours(Path(req["dir"]))
    if f == "exc_line":
        return E._exc_line(t)
    if f == "install_crash":
        return list(E._install_crash(t))
    if f == "net_cause":
        return list(E._net_cause(t))
    if f == "route":
        return E._route(Path(req["dir"]))
    if f == "fresh":
        return E._fresh(Path(req["path"]), req["since"])
    d = Path(req.get("dir") or ".")
    if f == "addons":
        return E._addons(man)
    if f == "missing_addons":
        return E._missing_addons(d, man)
    if f == "missing_core":
        return E._missing_core(d, man)
    if f == "dxvk_gone":
        return E._dxvk_gone(d, man)
    if f == "feed_shaders":
        return list(E._feed_shaders(d, man))
    if f == "opti_log":
        r = E._opti_log(d)
        return None if r is None else str(r)
    if f == "user_data_names":
        return E._user_data_names(d, req["exe"])
    if f == "game_ran":
        return list(E._game_ran(d, req["exe"], req["since"], set(req["ours"])))
    if f == "windows_crash":
        c, said = E.windows_crash(d, req["exe"])
        return None if c is None else [[c.when, c.exe, c.module, c.code, c.provider], list(said)]
    raise KeyError(f)


def _run_json(r) -> dict:
    from dataclasses import asdict
    return asdict(r)


def py_answer(req: dict):
    try:
        with patched(None if req["op"] == "chain.replay" else req.get("machine")):
            return {"ok": _call(req["op"], req)}
    except Exception as e:  # an uncaught exception is an answer
        return {"err": type(e).__name__}


# --------------------------------------------------------------- fixtures

def touch(p: Path, data=b"", mtime: float | None = None) -> Path:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(data.encode("utf8") if isinstance(data, str) else data)
    if mtime is not None:
        os.utime(p, (mtime, mtime))
    return p


def cuts(t: str) -> list[str]:
    """A log, and the same log cut short in three places."""
    if not t:
        return [t]
    n = len(t)
    return [t, t[: n // 2], t[n // 3:], t[: max(1, n - 17)]]


def layer_requests(base: Path, m: dict):
    for man in MANS:
        s = _man(man)
        yield {"op": "layer.through_layer", "man": s}
        yield {"op": "layer.dxvk_files", "man": s}
        for nc in (None, "C:\\x\\ReShade32.json", "!err"):
            yield {"op": "layer.layer_clash", "man": s, "machine": dict(m, name_clash=nc)}
        for loaded, missing in ((["C:\\g\\dxgi.dll", "C:/g/d3d11.dll"], []), ([], ["b/x.addon64"]),
                                (["C:\\g\\DXGI.dll"], ["dlss5-feed.addon64", "a\\dlss5-feed.addon64"]),
                                (["C:\\g\\other.dll", "C:\\g\\dxgi.dll"], [])):
            for tense in ("when it last ran", "at 12:00"):
                yield {"op": "layer.layer_detail", "man": s, "loaded": loaded, "missing": missing,
                       "tense": tense}
    for names in ('["a.ADDON64"]', '["x.dll", 5]', "[]", "null", '"abc.addon32"', "7", '{"q.addon32": 1}',
                  '[null, 1.5, "y.addon32"]', '["x.addon64 "]'):
        yield {"op": "layer.addon_in", "names": names}


def helper_requests(base: Path):
    hosts = texts("host")
    feeds = texts("feed")
    banner = "01:20:34.841 dlss5-feed-host64 1.16.0 attached\n"
    made = [
        banner + "01:20:35.000 [host] Present failed 0x887a0005 (x)\n01:20:36.000 [host] DLSS 5 add-on file: a.addon64\n",
        banner + "01:20:35.000 [host] neural consumer outcome: did not intercept anything\n"
                 "01:20:35.100 [host] DLSS 5 add-on: v1.2.3\nNeuralUplift=1\n",
        banner + "[host] neural consumer outcome: feature 18 failed (ReShade.log is unavailable)\n",
        banner + "[host] neural consumer outcome: feature 18 failed\nNeuralUplift=1 NeuralUplift=0\n",
        banner + "[HOST] PRESENT FAILED 0X887A0005\n" + banner + "[host] neural consumer outcome:   did not intercept " + "z" * 300 + "\n",
        "no banner [host] Present failed 0x887A0005\n",
        "00:00:01.000 dlss5-feed-host stack lost CRASH\n" * 30,
    ]
    for t in hosts + made + HOSTILE:
        for c in cuts(t):
            yield {"op": "helper.session", "text": c}
            yield {"op": "helper.excerpt", "text": c}
            yield {"op": "helper.verdict", "htext": c, "rep": {}}
        yield {"op": "helper.excerpt", "text": t, "n": 0}
        yield {"op": "helper.excerpt", "text": t, "n": 3}
    for st in ("01:20:34.841", "23:59:59:999", "1:2:3.4", "", "99:99:99.999", "\u0661\u0662:00:00.000x",
               "01:20:34,841", "01:20:34.84"):
        yield {"op": "helper.clock", "text": st}
    feed = touch(base / "h" / "feed.log", "x", 1_700_000_000)
    host = touch(base / "h" / "host.log", "x", 1_700_000_100)
    far = touch(base / "h" / "far.log", "x", 1_700_009_000)
    spawn = "01:20:34.800 [feed32] host spawned\n"
    lost = "01:20:49.900 [feed32] host lost: pipe never appeared\n"
    perf = ("01:21:00.000 [feed32] 600 frames: feed CPU 1.25 ms/frame | x (135.2 fps) | pipe write 0.4 ms\n")
    hs = [banner + "01:20:35.000 [host] a\n", banner + "01:20:52.800 [host] NVSDK_NGX_D3D12_Init -> 0x00000001 (Success)\n",
          "01:10:00.000 [host] early\n", banner + "23:59:00.000 [host] x\n", "", "garbage\n",
          "01:20:52.800 [host] NVSDK_NGX_D3D12_Init -> 0x1 (Success)\n", banner + "05:00:00.000 [host] later\n"]
    fs = [spawn + lost, lost, spawn, spawn + perf, perf + "present probe: 0 presents / 600 frames fed\n"
          "the game kept presenting\n", spawn + lost + perf, "23:59:58.000 [feed32] host spawned\n" + lost,
          perf.replace("135.2", "\u0661\u0662")] + feeds[:40]
    for ft in fs:
        for ht in hs:
            for a, b in ((feed, host), (feed, far), (feed, base / "h" / "none.log")):
                yield {"op": "helper.same_launch", "text": ft, "htext": ht, "feed": str(a), "host": str(b)}
            for stale in (False, True):
                yield {"op": "helper.fed", "text": ft, "htext": ht, "stale": stale, "rep": {}}


def process_requests(base: Path, m: dict):
    d = base / "proc" / "Game"
    rlog = "04:09:00:100 [1] | INFO | Initializing crosire's ReShade version '6.4'\n" \
           "04:12:59:122 [55536] | INFO | Registered add-on \"DLSS 5 Bridge\"\n04:20:00:000 [1] | INFO | Exiting\n"
    at = time.mktime((2026, 1, 1, 4, 10, 0, 0, 0, -1))
    touch(d / "ReShade.log", rlog, at + 600)
    touch(d / "dlss5-autopilot.json", "{}", at - 600)
    for a in ("0", "null", '"x"', '"%s"' % at, str(at), str(at + 0.5), "true", "[1]", "1e400", "-5",
              str(at + 4000), str(at - 3000), str(at + 1000), "NaN", '"nan"', str(at - 8 * 3600)):
        yield {"op": "process.older", "dir": str(d), "at": a}
    d2 = base / "proc" / "Old"
    touch(d2 / "ReShade.log", rlog, at - 100)
    yield {"op": "process.older", "dir": str(d2), "at": str(at)}
    d3 = base / "proc" / "NoClock"
    touch(d3 / "ReShade.log", "nothing here\n", at + 100)
    yield {"op": "process.older", "dir": str(d3), "at": str(at)}
    d4 = base / "proc" / "Bad"
    touch(d4 / "ReShade.log", b"\xff\xfe" + "04:30:00:000 x Registered add-on".encode("utf-16-le"), at + 100)
    yield {"op": "process.older", "dir": str(d4), "at": str(at)}
    d5 = base / "proc" / "Hour"
    touch(d5 / "ReShade.log", "77:12:00:000 x Registered add-on x\n", at + 100)
    yield {"op": "process.older", "dir": str(d5), "at": str(at)}
    yield {"op": "process.older", "dir": str(base / "proc" / "missing"), "at": str(at)}

    # _loaded_note: a sightings record per shape
    rec = Path(m["record"])
    shapes = [
        {"at": at, "ours": ["dxgi.dll", "dlss5-feed.addon64"], "missing": ["nvngx_dlssnr.dll", "x.addon64"]},
        {"at": at, "ours": [], "missing": ["dlss5-bridge.addon64", "nvngx_dlssnr.dll", "dxgi.dll"]},
        {"at": at, "ours": ["dxgi.dll"], "missing": []},
        {"at": at, "ours": [], "missing": [], "refused": "access denied"},
        {"at": at + 9000, "ours": ["dxgi.dll"]},
        {"at": "x", "ours": ["dxgi.dll"]},
        {"at": at, "ours": [5, "dxgi.dll"], "missing": "nvngx_dlssnr.dll"},
        {"at": at, "ours": "dxgi.dll", "missing": 5},
        {"at": None, "ours": ["dxgi.dll"]},
        {"ours": ["dxgi.dll"]},
        {"at": at, "missing": ["renodx-dlss5.addon64", "dlss5-feed.addon64", "standalone-dlssnr.addon64",
                               "d3d11.dll", "d3d9.dll"]},
        [], 5, {},
    ]
    for i, sh in enumerate(shapes):
        g = base / "proc" / f"g{i}"
        touch(g / "dlss5-autopilot.json", "{}", at - 60)
        if i % 3 == 0:
            touch(g / "ReShade.log", rlog, at + 30)
        records = {os.path.normcase(str(g)): sh}
        touch(rec, json.dumps(records))
        for man in MANS[:4] + [MANS[9], MANS[-1], {"files": 5}, {"dxvk": True, "proxy": "dxgi.dll"}]:
            for r in REPS:
                yield {"op": "process.loaded_note", "dir": str(g), "man": _man(man), "rep": r,
                       "machine": m, "_rec": json.dumps(records), "_n": i}
    for name in ("DLSS 5 Neural Rendering", " dlss 5 feed 0.15 ", "DLSS 5 Bridge", "RenoDX DLSS", "renodx dlss ",
                 "DLSS5 NR Pre-Upscale", "neural-upstream", "Standalone DLSS-NR + SR", "GITC Uplift", "x",
                 "\u0130 uplift", "DLSS 5 DX11 Bridge 1.0.3", "DLSS 5 NR on AMD", " dlssnr-amd page "):
        for route in ("feeder", "bridge", "native", "renodx", "upstream", "standalone", "uplift", "remix", "amd", "",
                      "foveated"):
            yield {"op": "process.route_owns", "name": name, "route": route}
    for name in ("CheekyFoveatedDLSS", " cheeky ", "CHEEKY host", "Cheeky\u0130"):
        for route in ("foveated", "feeder", "amd"):
            yield {"op": "process.route_owns", "name": name, "route": route}
    loadeds = [["DLSS 5 Feed 0.15", "DLSS 5 Swapper", "OptiScaler", "ReShade NGX hook", "nvngx wrapper",
                "HDR mod", "dlss 5 feed 0.15", "GITC Uplift", "ngxfoo", "Universal RTX 40 MFG Unlock V1.2",
                "DLSS 5 DX11 Bridge 1.0.3", "NEURAL thing", "\u0130 dlss"],
               ["DLSS 5 DX11 Bridge 1.0.3"], []]
    for lo in loadeds:
        for route in ("feeder", "bridge", "native", "upstream", "uplift"):
            yield {"op": "process.foreign_hooks", "loaded": lo, "route": route}
    for fo in (["A", "B", "C", "D"], ["DLSS 5 DX11 Bridge 1.0"], [], ["DX11 Bridge x", "other"]):
        for r in REPS + [{"verdict": "Loaded and set up"}, {"verdict": "The bridge delivered at least 3 frames"},
                         {"verdict": ""}, {"verdict": "Working. "}]:
            yield {"op": "process.name_foreign_hooks", "rep": r, "foreign": fo}


def live_requests(base: Path):
    bridges = texts("bridge")
    rsh = texts("reshade")
    att = "13:20:01.500  dlss5-bridge 1.4.12 (built Nov 10 2026) attached.\n"
    made = [
        att + "13:20:02.000  [bridge] frame 1 delivered (1920x1080)\n"
              "13:20:12.000  [bridge] 600 frames: bridge CPU 0,42 ms/frame | frame interval 16,6 ms (60,1 fps) WINDOW NOT IN FOCUS\n"
              "13:20:13.000  [bridge] evaluate failed with result 0xBAD00001, NVSDK_NGX_Result_Fail,\n"
              "13:20:14.000  [bridge] exception 0xC0000005 at x\n"
              "13:20:14.100  [bridge]   it faulted in C:\\Windows\\System32\\nvwgf2umx.dll\n"
              "13:20:14.200  [bridge] stopped: evaluate. The game renders normally\n",
        att + "The previous run crashed\n13:00:00.000 x 12:00:00.000 exception 0xDEADBEEF\n\n"
              "13:20:02.000  [synth] the D3D12 evaluate raised exception 0xC0000005 after 1234 delivered frames\n"
              "13:20:02.100  [synth]   it faulted in D:/x/y.dll\n",
        att + "13:20:02.000  [vkmirror] frame 5 recorded (x)\n[vkmirror] ReShade created an effect runtime on D3D12\n"
              "[vkmirror] the effect runtime is not Vulkan. The game's own DLSS was forwarded\n",
        att + "[bridge] CreateFeature failed with result 0xBAD00005, NVSDK_NGX_Result_FAIL_Denied,\n"
              "CreateFeature calls: 0, EvaluateFeature calls: 0\n",
        att + "CreateFeature calls: 0, EvaluateFeature calls: 0\n",
        att + "### CRASH RECORDED ###\nline\n  exception 0xC0000409 here\n  module in: C:\\g\\bad.dll\n"
              "[bridge] stopped: command list -- the results are named above --. The game renders normally\n",
        att + "[bridge] 1200 frames delivered so far.\n[synth] optical flow: the driver's optical flow engine has stopped\n",
        att + "[bridge] frame 1 delivered (1x1)\n[bridge] evaluate failed with result 0x1, a\n"
              "[bridge] evaluate failed with result 0x2, b,\n[bridge] stopped: evaluate; the lines above say why. The game renders normally\n",
        att + "[bridge] stopped: something odd. The game renders normally\n[bridge] evaluate raised exception 0xC0000005 -- disabling\n",
        att + "The previous run crashed\n" + "13:00:00.000 x 12:00:00.000 y\n" * 70,
        "no attached line\n[bridge] frame 3 delivered\n",
        att + att.replace("13:20:01", "13:25:00") + "[bridge] feature ready\n",
    ]
    for t in bridges + made + HOSTILE:
        for c in cuts(t):
            yield {"op": "live.session", "text": c}
            yield {"op": "live.read_bridge", "text": c}
            yield {"op": "live.drop_carried", "text": c}
            yield {"op": "live.own", "text": c}
            yield {"op": "live.excerpt", "text": c}
        for n, b, w in ((0, 900, 200), (2, 100, 40), (20, 5000, 500), (6, 0, 10)):
            yield {"op": "live.excerpt", "text": t, "n": n, "budget": b, "width": w}
        for ln in t.splitlines()[:30]:
            yield {"op": "live.quote", "text": ln}
            yield {"op": "live.quote", "text": ln, "width": 20}
    regs = ['13:19:59:000 [1] | INFO | Registered add-on "DLSS 5 Bridge" v1\n',
            '13:20:05.000 x Registered add-on "DLSS 5 Bridge"\n', '00:00:10:000 Registered add-on "DLSS 5 Bridge"\n',
            '23:59:59:000 Registered add-on "DLSS 5 Bridge"\n', "", "Registered add-on \"DLSS 5 Bridge\"\n"]
    atts = [att, att.replace("13:20:01", "00:00:30"), att.replace("13:20:01", "23:59:58"), "", "attached."]
    for a in atts:
        for r in regs + rsh[:30]:
            yield {"op": "live.tied", "text": a, "rtext": r}
    d = base / "live" / "G"
    touch(d / "dlss5-bridge.log", made[0])
    for r in regs:
        yield {"op": "live.bridge_run", "dir": str(d), "rtext": r}
    yield {"op": "live.bridge_run", "dir": str(base / "live" / "none"), "rtext": regs[0]}
    big = d / "big.log"
    touch(big, att + "x" * 70000 + "\n" + "y\n" * 10 + "\xe9\n" + "[bridge] frame 9 delivered\n")
    for h, tl in ((65_536, 1_000_000), (100, 50), (10, 10), (0, 0), (5, 100000)):
        yield {"op": "live.bridge_text", "path": str(big), "head": h, "tail": tl}
    touch(d / "bad.log", b"\xff\xfe\x00" + att.encode("utf-16-le"))
    yield {"op": "live.bridge_text", "path": str(d / "bad.log")}
    yield {"op": "live.bridge_text", "path": str(d)}
    yield {"op": "live.bridge_text", "path": str(d / "nope.log")}
    runs = []
    for t in made + bridges:
        r = live.read_bridge(t)
        if r is not None:
            runs.append(_run_json(r))
    runs += [_run_json(live.BridgeRun(frames=1)), _run_json(live.BridgeRun(on_d3d12=True)),
             _run_json(live.BridgeRun(called=True)), _run_json(live.BridgeRun(asked_none=True)),
             _run_json(live.BridgeRun(recorded=1, refused="0x1, y", failed=["0x1 a"])),
             _run_json(live.BridgeRun(frames=5, failed=["0x1 a", "0x2"], fps="1.0", unfocused=True))]
    for run in runs:
        for synth in (False, True):
            for r in REPS[:2]:
                yield {"op": "live.verdict", "run": run, "panel": "DLSS 5 panel", "rtext": "", "synthetic": synth,
                       "rep": r}


def evidence_basic_requests(base: Path):
    ngx = ["===== NGX's own log of the failure above\nngx a -> 0x00000001\nngx b\nEND OF NGX'S OWN LOG\n[feed] after\n",
           "x\n===== NGX's own log\nngx\n01:00 [feed] own\nngx2\n",
           "===== NGX's own log\nonly ngx\nlast line no newline",
           "===== NGX's own log\n", "a ===== NGX's own log b\n\n[feed]\n===== NGX's own log\nend of ngx\u017f own log\nz",
           "===== NGX's own log", "\n===== NGX's own log\nx\n"]
    for t in texts("feed") + ngx + HOSTILE:
        yield {"op": "evidence.strip_ngx", "text": t}
        yield {"op": "evidence.last_feed_session", "text": t}
        yield {"op": "evidence.attached", "text": t}
        yield {"op": "evidence.fault_chain", "text": t}
        yield {"op": "evidence.fault_chain", "text": t, "kind": "crash"}
    for t in texts("reshade") + HOSTILE:
        for c in cuts(t):
            yield {"op": "evidence.last_session", "text": c}
            yield {"op": "evidence.reshade_died_early", "text": c}
        yield {"op": "evidence.nrpre_picks", "lines": t.splitlines()}
    chains = ["crash stack, by module (innermost first): a.dll <- b.dll <-  <- c.dll\n",
              "evaluate fault stack, by module (innermost first):\n  x <- y\n", "crash stack, by module (innermost first):"]
    for t in chains:
        yield {"op": "evidence.fault_chain", "text": t}
        yield {"op": "evidence.fault_chain", "text": t, "kind": "crash"}
    for n in ("DLSS5 NR Pre-Upscale", " neural-UPSTREAM ", "Standalone DLSS-NR + SR", "x standalone-dlssnr",
              "", "\u0130", "DLSS 5 Feed 0.14.0-beta.5", "DLSS 5 Feed v1.2", "1.2.3", "Feed 1.0-rc", "a  2\n",
              "DLSS 5 Feed 0.14.0-beta.5-x", "feed \u0661\u0662"):
        yield {"op": "evidence.upstream_named", "text": n}
        yield {"op": "evidence.standalone_named", "text": n}
        yield {"op": "evidence.family", "text": n}
        yield {"op": "evidence.in_", "text": n, "group": ["dlss 5 feed 0.14.0-beta.5", "X"]}
    sizes = ["1920x1080", "1920x1071", "160x28", "x", "1x2x3", " 3 x 4 ", "\u0661x2", "1_0x5", "-5x5",
             "99999999999999999999x9", "0x0", ""]
    for a in sizes:
        yield {"op": "evidence.area", "text": a}
        for b in sizes:
            yield {"op": "evidence.near", "a": a, "b": b}
    for sz in (sizes, ["1x1", "1x1 "], [], ["2x2", "4x1", "1x4"]):
        yield {"op": "evidence.biggest", "sizes": sz}
    t = base / "ev"
    f1 = touch(t / "a.log", "x" * 100 + "\u00e9" * 3, 1_700_000_000)
    f2 = touch(t / "b.log", b"\xff\xfe\x00\x01abc", 1_700_000_200)
    f3 = touch(t / "c.log", "", 1_700_000_400)
    for p in (f1, f2, f3, t, t / "none"):
        for lim in (400_000, 2, 101, 0):
            yield {"op": "evidence.tail", "path": str(p), "limit": lim}
        for q in (f1, f2, f3, t / "none"):
            yield {"op": "evidence.same_launch", "a": str(p), "b": str(q)}
            yield {"op": "evidence.same_launch", "a": str(p), "b": str(q), "tol": 250.0}
    mans = {"ok": '{"route": "feeder", "files": ["a"]}', "list": "[1]", "bad": "{", "bom": "\ufeff{}",
            "nan": '{"x": NaN, "y": 1e400, "z": 123456789012345678901234567890}', "deep": "[" * 5000,
            "u16": None, "bytes": None, "empty": ""}
    for k, v in mans.items():
        g = t / "m" / k
        if k == "u16":
            touch(g / "dlss5-autopilot.json", '{"a": 1}'.encode("utf-16"))
        elif k == "bytes":
            touch(g / "dlss5-autopilot.json", b'{"a": "\xff\xfe"}')
        else:
            touch(g / "dlss5-autopilot.json", v, 1_700_000_000)
        yield {"op": "evidence.manifest", "dir": str(g)}
        yield {"op": "evidence.installed_at", "dir": str(g)}
        yield {"op": "evidence.manifest_file", "dir": str(g)}
    leg = t / "m" / "legacy"
    touch(leg / "dlss5-installer.json", '{"route": "old"}')
    (leg / "dlss5-autopilot.json").mkdir(parents=True, exist_ok=True)
    for g in (leg, t / "m" / "none"):
        yield {"op": "evidence.manifest", "dir": str(g)}
        yield {"op": "evidence.installed_at", "dir": str(g)}
        yield {"op": "evidence.manifest_file", "dir": str(g)}


def _sight(name="Game.exe", path="C:\\G\\Game.exe", refused="", paths=None, ours=(), elsewhere=(), missing=(),
           graphics=()):
    return {"proc": {"pid": 5, "ppid": 1, "name": name, "path": path},
            "loaded": {"pid": 5, "exe": path, "paths": list(paths if paths is not None else ["a"] * 120),
                       "refused": refused},
            "ours": list(ours), "elsewhere": list(elsewhere), "missing": list(missing), "graphics": list(graphics)}


def evidence2_requests(base: Path, m: dict, games: list[Path]):
    at = time.mktime((2026, 1, 1, 4, 10, 0, 0, 0, -1))
    root = base / "ev2"
    g = root / "Game"
    touch(g / "dlss5-autopilot.json", "{}", at - 600)
    touch(g / "Game.exe", b"MZ")
    unreal = root / "UE" / "Proj" / "Binaries" / "Win64"
    touch(unreal / "Proj-Win64-Shipping.exe", b"MZ")
    (root / "UE" / "Engine").mkdir(parents=True, exist_ok=True)
    unity = root / "Unity"
    touch(unity / "UnityPlayer.dll", b"MZ")
    touch(unity / "U.exe", b"MZ")
    ue1 = root / "UE1" / "System"
    for n in ("Game.exe", "Core.dll", "Engine.dll", "D3DDrv.dll"):
        touch(ue1 / n, b"MZ")
    ue1b = root / "UE1b" / "System"
    for n in ("Game.exe", "Core.dll", "Engine.dll", "OpenGLDrv.dll"):
        touch(ue1b / n, b"MZ")
    touch(ue1b / "Game.ini", "[Engine.Engine]\nGameRenderDevice=OpenGLDrv.OpenGLRenderDevice\n")
    starter = root / "Starter"
    touch(starter / "Launch.exe", b"MZ")
    touch(starter / "Binaries" / "Win64" / "Real-Win64-Shipping.exe", b"MZ")
    mans = [
        {"files": ["dxgi.dll", "dlss5-feed.addon64", "nvngx_dlssnr.dll", "reshade-shaders/x.fx"], "proxy": "dxgi.dll",
         "exe": "Game.exe"},
        {"files": ["dxgi.dll", "d3d11.dll"], "dxvk": True, "proxy": "(vulkan layer)", "exe": "Game.exe", "bitness": 32},
        {"files": ["renodx-dlss5.addon64"], "proxy": "(vulkan layer)", "exe": "game.EXE"},
        {"files": [], "proxy": "d3d12.dll", "exe": "Other.exe", "kind": "video"},
        {"files": ["d3d12.dll", "OptiScaler.ini"], "proxy": "d3d12.dll", "exe": "Game.exe"},
        {"files": ["dxgi.dll"], "proxy": "dxgi.dll", "exe": "U.exe"},
        {"files": ["dxgi.dll"], "proxy": "dxgi.dll", "exe": "Proj-Win64-Shipping.exe"},
        {"files": ["winmm.dll"], "proxy": "winmm.dll", "exe": "Launcher.exe"},
        {}, {"files": 5}, {"files": ["dxgi.dll"], "exe": 5, "proxy": 7},
        {"files": ["reshade-shaders/Shaders/DLSS5_AIO_Feed.fx", "vort_motion.fx", "x\\vort_Motion.FX"],
         "proxy": "d3d11.dll", "exe": "Game.exe"},
    ]
    sights = [
        [], [_sight(refused="access is denied")], [_sight(name="Other.exe", path="C:\\G\\Other.exe")],
        [_sight(elsewhere=["C:\\Windows\\System32\\dxgi.dll", "C:/x/nvngx_dlss.dll",
                           "C:\\Windows\\System32\\nvngx_x.dll"])],
        [_sight(elsewhere=["D:\\streamline\\nvngx_dlss.dll"], ours=["C:\\G\\dxgi.dll"])],
        [_sight(ours=["C:\\G\\dxgi.dll", "C:\\G\\d3d11.dll"], missing=["dlss5-feed.addon64"])],
        [_sight(ours=["C:\\G\\dlss5-feed.addon64", "C:\\G\\dxgi.dll"])],
        [_sight(ours=["C:\\G\\x.dll"])],
        [_sight(graphics=["d3d9.dll"])], [_sight(graphics=["ddraw.dll"])],
        [_sight(graphics=["opengl32.dll", "vulkan-1.dll"])],
        [_sight(graphics=[], paths=["a"] * 20)], [_sight(graphics=[], paths=["a"] * 60)],
        [_sight(graphics=[], paths=[])],
        [_sight(graphics=["dxgi.dll", "d3d9.dll"])],
        [_sight(name="game.exe", path="C:\\G\\game.exe", ours=["C:\\G\\d3d12.dll"]), _sight()],
        [_sight(path="")],
    ]
    for i, man in enumerate(mans):
        ms = _man(man)
        for dirx in (g, unity, unreal, starter):
            for sg in sights:
                mm = dict(m, sightings=sg, name_clash="C:\\x.json" if i == 1 else None)
                for r in REPS[:2]:
                    yield {"op": "evidence.live_evidence", "dir": str(dirx), "man": ms, "rep": r, "machine": mm}
                    for lo in (False, True):
                        yield {"op": "evidence.opti_sighting", "dir": str(dirx), "man": ms, "rep": r, "machine": mm,
                               "logging_on": lo}
        yield {"op": "evidence.live_evidence", "dir": str(g), "man": ms, "rep": {},
               "machine": dict(m, inspect_err=True)}
    # remembered sightings, through the record (live_evidence) and directly
    seens = [
        {"at": at, "name": "Game.exe", "refused": "access is denied"},
        {"at": at, "name": "Other.exe", "exe": "C:\\G\\Other.exe"},
        {"at": at, "name": "Other.exe"},
        {"at": at, "name": "Game.exe", "elsewhere": ["C:\\Windows\\System32\\dxgi.dll", "C:\\a\\nvngx_dlss.dll"]},
        {"at": at, "name": "Game.exe", "elsewhere": ["C:\\a\\nvngx_dlss.dll"]},
        {"at": at, "name": "Game.exe", "ours": ["dxgi.dll", "d3d11.dll"], "missing": ["x.addon64"]},
        {"at": at, "name": "Game.exe", "ours": ["dlss5-feed.addon64"]},
        {"at": at, "name": "Game.exe", "ours": ["dxgi.dll"]},
        {"at": at, "name": "Game.exe", "graphics": ["d3d9.dll", "d3d8.dll"], "modules": 300},
        {"at": at, "name": "Game.exe", "graphics": [], "modules": 30},
        {"at": at, "name": "Game.exe", "graphics": [], "modules": 300},
        {"at": at, "name": "Game.exe", "graphics": [], "modules": True},
        {"at": at, "name": "Game.exe", "graphics": [], "modules": 30.0},
        {"at": at, "name": "Game.exe", "graphics": "d3d9.dll", "modules": 30},
        {"at": at, "name": "Game.exe"}, {"at": at}, {"at": "x", "name": "Game.exe"}, {},
        {"at": at, "name": "Game.exe", "ours": "dxgi.dll", "elsewhere": [5]},
        {"at": at, "name": "Game.exe", "ours": [5], "missing": 5},
        {"at": at, "name": 7, "exe": 9, "ours": ["dxgi.dll"], "refused": ""},
        {"at": at, "name": "Game.exe", "elsewhere": "C:\\x\\dxgi.dll"},
        {"at": at, "now": True, "name": "Game.exe", "exe": "D:\\Else\\Game.exe", "ours": ["d3d12.dll"]},
        {"at": at, "name": "Game.exe", "exe": "D:\\Else\\Game.exe", "elsewhere": ["D:\\x\\d3d12.dll"]},
        {"at": at, "name": "Other.exe", "exe": "C:\\G\\Other.exe", "ours": ["d3d12.dll"]},
        {"at": at, "name": "Game.exe", "exe": "rel\\Game.exe", "modules": 400, "graphics": ["d3d12.dll"],
         "missing": ["dlss5-feed.addon64", "reshade-shaders/x.fx", "nvngx_dlssnr.dll"]},
    ]
    rec = Path(m["record"])
    for j, sn in enumerate(seens):
        sj = json.dumps(sn)
        for i, man in enumerate(mans):
            ms = _man(man)
            for dirx in (g, unity, starter):
                yield {"op": "evidence.remembered", "dir": str(dirx), "man": ms, "seen": sj, "rep": {},
                       "machine": dict(m, name_clash="C:\\x.json" if i == 1 else None)}
        for dirx in (g, starter, unity):
            touch(rec, json.dumps({os.path.normcase(str(dirx)): sn}))
            for i, man in enumerate(mans):
                ms = _man(man)
                yield {"op": "evidence.live_evidence", "dir": str(dirx), "man": ms, "rep": {}, "machine": m,
                       "_rec": j}
                for lo in (False, True):
                    yield {"op": "evidence.opti_sighting", "dir": str(dirx), "man": ms, "rep": {}, "machine": m,
                           "logging_on": lo, "_rec": j}
            yield {"op": "evidence.loaded_block", "dir": str(dirx), "machine": m, "_rec": j}
    touch(rec, "{")
    yield {"op": "evidence.loaded_block", "dir": str(g), "machine": m, "_rec": "bad"}
    for man in mans:
        ms = _man(man)
        for gr in (None, "[]", '["d3d9.dll"]', '["DDRAW.dll"]', '["ddraw.dll", "opengl32.dll"]', '["dxgi.dll"]',
                   '"d3d9.dll"', '[5, "vulkan-1.dll", "d3d8.dll", "d3d9.dll"]'):
            for dirx in (g, unity, unreal):
                for when_ in ("", "01 Jan 04:10"):
                    yield {"op": "evidence.wrong_api", "dir": str(dirx), "man": ms, "rep": {}, "running": "G.exe",
                           "app": "game", "graphics": gr, "when": when_}
            yield {"op": "evidence.process_says_not_dxgi", "man": ms, "graphics": gr}
            for mod in ("0", "1", "44", "45", "true", "30.0", "null", '"30"', "99999999999999999999"):
                for dirx in (g, starter):
                    yield {"op": "evidence.starter", "dir": str(dirx), "man": ms, "rep": {}, "running": "Launch.exe",
                           "when": "at 01 Jan", "modules": mod, "graphics": gr if gr is not None else "null"}
                yield {"op": "evidence.not_drawing", "man": ms, "rep": {}, "running": "G.exe", "when": "x",
                       "modules": mod, "graphics": gr if gr is not None else "null"}
        for dirx in (g, unity, unreal, starter, ue1, ue1b):
            yield {"op": "evidence.engine_says_not_dxgi", "dir": str(dirx), "man": ms}
            yield {"op": "evidence.wrong_api", "dir": str(dirx), "man": ms, "rep": {}, "running": "G.exe",
                   "app": "game", "graphics": None, "when": ""}
        for lay in ([True, True], [True, False], [False, False], [False, True]):
            yield {"op": "evidence.layer_gone", "man": ms, "machine": dict(m, layer=lay)}
        for op in ("addons", "missing_addons", "missing_core", "dxvk_gone", "feed_shaders"):
            yield {"op": "evidence." + op, "man": ms, "dir": str(g)}
    for tool in ("", "2.1.1", "1.5.0", "9.0", "2.1.1-beta", "abc", "2.1.10"):
        yield {"op": "evidence.stale_install", "man": json.dumps({"tool": tool}), "rep": {}}
    yield {"op": "evidence.stale_install", "man": json.dumps({"tool": 5}), "rep": {}}
    for i, ini in enumerate(["[RenoDX.DLSS5]\nNeuralUplift=1\n", "[renodx.dlss5]\nNeuralUplift=0\n",
                             "[RenoDX.DLSS5]\nNeuralUplift=\n", "[ADDON]\nOverlayCollapsed=1\n",
                             "[RenoDX.DLSS5]\nNeuralUplift= Off \n", "", "\ufeff[RenoDX.DLSS5]\nneuraluplift=yes\n",
                             "[RenoDX.DLSS5]\nOther=1\n[ADDON]\nOverlayCollapsed=\n"]):
        d = root / "ini" / str(i)
        touch(d / "ReShade.ini", ini)
        yield {"op": "evidence.addon_switch", "dir": str(d), "man": "{}", "rep": {}}
    yield {"op": "evidence.addon_switch", "dir": str(root / "ini" / "none"), "man": "{}", "rep": {}}
    tbs = ['Traceback (most recent call last):\n  File "C:\\x\\core\\installer.py", line 5, in install\n    x\n'
           'core.net.Unreachable: github.com: [WinError 10061] connection refused\n',
           '  File "core/net.py", line 1, in get\nTimeoutError: timed out\n',
           '  File "core\\ui\\installer.py", line 1, in x\nOSError: disk\n',
           '  File "core/library.py", line 9, in y\nValueError: x\n',
           '  File "C:/a/installer.py", line 3, in z\nPermissionError: [Errno 13] Permission denied\n',
           '  File "installer.py", line 3, in z\n\nThe above exception was the direct cause\n  File "x"\n',
           '  File "x/dlss.py", line 3, in z\nWinError 10013 blocked\n', "", "no traceback here",
           '  File "x/net.py", line 3, in z\nssl.SSLError: CERTIFICATE_VERIFY_FAILED\n',
           '  File "x/net.py", line 3, in z\nUnreachable: dl.example.com: getaddrinfo failed\n',
           '  File "x/net.py", line 3, in z\n' + "E" * 400 + " no space left on device\n"]
    for tb in tbs:
        yield {"op": "evidence.exc_line", "text": tb}
        yield {"op": "evidence.install_crash", "text": tb}
        yield {"op": "evidence.net_cause", "text": tb}
        yield {"op": "evidence.crash_verdict", "text": tb, "man": "{}", "rep": {}}
        yield {"op": "evidence.net_stop", "text": tb, "man": "{}", "rep": {"verdict": "x"}}
    sh = ["Failed to compile lumenite_RTAO.fx: error\nFailed to compile dlss5_feed.fx\n",
          "Failed to load 'C:\\x\\dlss5-feed.addon64' with error code 126\nFailed to load C:/y/a.dll.fxq\n",
          "Failed to compile vort_Motion.fx\nFailed to compile vort_Motion.fx\nFailed to load a.fxh\n"
          "Failed to compile " + "z" * 300 + "\n"]
    for t in sh + texts("reshade")[:60]:
        for tech in ("", "vort_Motion", "LUMENITE_KERNEL"):
            yield {"op": "evidence.shader_failures", "text": t, "tech": tech, "man": "{}", "rep": {}}
    for run, when_ in (("is running", "right now"), ("ran at 01 Jan", "at 01 Jan")):
        for app in ("game", "app"):
            yield {"op": "evidence.no_log_written", "running": "G.exe", "when": when_,
                   "ours": ["C:\\a\\x.addon64", "b/y.dll", "x.addon64"], "app": app, "man": "{}", "rep": {}}
            yield {"op": "evidence.layer_not_reached", "running": "G.exe", "when": run, "app": app, "man": "{}",
                   "rep": {}}
    for ps in (json.dumps(["C:\\Windows\\System32\\nvngx_x.dll", "C:/a/NVNGX_dlss.dll", "x.dll", 5]), "null",
               '"nvngx"', "7"):
        yield {"op": "evidence.not_ngx_runtimes", "paths": ps}
    for a, b in (("C:\\x", "c:/X/"), ("C:\\x\\..\\y", "C:\\y"), (str(g), str(g).upper()), ("rel", "rel\\."),
                 ("", ""), ("C:\\a", "D:\\a")):
        yield {"op": "evidence.same_dir", "a": a, "b": b}
        yield {"op": "evidence.relpath", "a": a, "b": b}
        yield {"op": "evidence.commonpath", "paths": [a, b]}
    yield {"op": "evidence.commonpath", "paths": []}
    yield {"op": "evidence.commonpath", "paths": ["C:\\a\\b\\c", "C:\\A\\b\\d", "C:/a/./b"]}
    for e in ("Launcher.exe", "game.exe", "", "EpicGamesLauncher.exe", "x/Setup.exe", "launch.exe",
              "Game_Launcher.EXE"):
        yield {"op": "evidence.launcher_installed", "text": e}
    layouts = {
        "opti": ["OptiScaler.log"], "trex": [".trex/NvRemixBridge.exe"], "trex2": ["mod.TREX/nvremixbridge.exe"],
        "trexdir": [".trex/x"], "bridge": ["dlss5-bridge.addon64"], "up": ["nvngx.dll.addon64", "dlss5-feed.addon64"],
        "feed": ["dlss5-feed.log"], "helper": ["dlss5-feed-helper.addon64"], "sa": ["nvngx.dll"],
        "upl": ["gitc-uplift.addon32"], "rsf": ["renodx-dlss.addon64"], "nat": ["renodx-dlss5.addon64"],
        "none": ["readme.txt"], "remix": [".trex/nvngx_dlssnr.dll", ".trex/d3d9.dll"],
        "logs": ["Logs/b.log", "Logs/a.LOG", "Logs/c.txt"], "logs2": ["Logs/x.log/inner"],
        "marks": ["OptiScaler.ini", "nvngx_dlssnr.dll"],
        "amd": ["dlssnr_amd.addon64"], "amdini": ["dlssnr-amd.ini"], "amd32": ["dlssnr_amd.addon32"],
        "amdhand": ["dlssnr_amd.addon64", "dlssnr-amd-install.txt"],
    }
    for name, files in layouts.items():
        d = root / "lay" / name
        for k, f in enumerate(files):
            touch(d / f, "x", 1_700_000_000 + k * 10)
        yield {"op": "evidence.route_from_files", "dir": str(d)}
        yield {"op": "evidence.anything_of_ours", "dir": str(d)}
        yield {"op": "evidence.opti_log", "dir": str(d)}
    for k, v in (("a", '{"path": "feeder"}'), ("b", '{"path": 5}'), ("c", '{"path": null}'), ("d", "[]")):
        touch(root / "rt" / k / "dlss5-autopilot.json", v)
        yield {"op": "evidence.route", "dir": str(root / "rt" / k)}
    f1 = touch(root / "fr" / "a.log", "x", 1_700_000_000)
    for since in (0.0, 1_700_000_000.0, 1_700_000_060.0, 1_700_000_061.0, 2e9):
        for p in (f1, root / "fr", root / "fr" / "none"):
            yield {"op": "evidence.fresh", "path": str(p), "since": since}
    for dirx, exe in ((unreal, "Proj-Win64-Shipping.exe"), (g, "GameClient.exe"), (g, "Game64.exe"),
                      (root / "UE" / "Proj" / "Binaries", "x_x64.exe"), (g, ""), (g, "Game.exe"), (g, "64.exe"),
                      (root, "\u0130-SHIPPING.exe"), (Path("C:\\"), "a.exe")):
        yield {"op": "evidence.user_data_names", "dir": str(dirx), "exe": exe}
    ud = root / "ud"
    touch(ud / "Proj" / "Saved" / "Logs" / "Proj.log", "x", at + 500)
    touch(ud / "Proj" / "Saved" / "Config" / "WindowsClient" / "GameUserSettings.ini", "x", at + 900)
    touch(root / "UE" / "Proj" / "Saved" / "SaveGames" / "s.sav", "x", at + 700)
    touch(unreal / "dxgi.dll", "x", at + 2000)
    touch(unreal / "new.txt", "x", at + 1000)
    touch(g / "settings.cfg", "x", at + 100)
    touch(g / "x.dlss5-autopilot-backup", "x", at + 5000)
    mu = dict(m, user_data_roots=[str(ud)])
    for dirx, exe in ((unreal, "Proj-Win64-Shipping.exe"), (g, "Game.exe")):
        for since in (0, at - 1000, at, at + 800):
            for ours in ([], ["dxgi.dll", "new.txt"]):
                yield {"op": "evidence.game_ran", "dir": str(dirx), "exe": exe, "since": since, "ours": ours,
                       "machine": mu}
    for gd in games[:40]:
        yield {"op": "evidence.route_from_files", "dir": str(gd)}
        yield {"op": "evidence.anything_of_ours", "dir": str(gd)}
        yield {"op": "evidence.opti_log", "dir": str(gd)}
        yield {"op": "evidence.user_data_names", "dir": str(gd), "exe": gd.name + ".exe"}
        yield {"op": "evidence.engine_says_not_dxgi", "dir": str(gd),
               "man": json.dumps({"proxy": "dxgi.dll", "exe": gd.name + ".exe"})}
    touch(g / "dlss5-autopilot.json", json.dumps({"files": ["dxgi.dll", 5], "proxy": "dxgi.dll"}), at - 600)
    for c in (None, {"when": "2026-01-01 01:00:00", "exe": "Game.exe", "module": "dxgi.dll", "code": "0xc0000005",
                     "provider": "Application Error"},
              {"when": "", "exe": "Game.exe", "module": "", "code": "", "provider": ""},
              {"when": "x", "exe": "Game.exe", "module": "nvwgf2umx.dll", "code": "0xc0000409", "provider": "x"}):
        yield {"op": "evidence.windows_crash", "dir": str(g), "exe": "Game.exe", "machine": dict(m, crash=c)}


def _routes(f: str, req: dict):
    from core.diagnose import routes as R
    t = req.get("text", "")
    if f == "last_run":
        return R._last_run(t)
    if f == "is_note":
        return R._is_note(t)
    if f == "one_frame":
        return R._one_frame(t)
    if f == "section":
        return R._section(t, req["name"])
    if f == "overlay_key":
        return R._overlay_key(req["default"])
    rep = rep_in(req.get("rep"))
    if f == "check_inputs":
        R._check_inputs(t, req["upscaler"], rep)
        return rep_out(rep)
    man = json.loads(req["man"]) if req.get("man") is not None else None
    if man is not None and not isinstance(man, dict):
        raise AttributeError("man")
    d = Path(req["dir"]) if req.get("dir") is not None else None
    if f == "display_filter_window":
        return R._display_filter_window(man, d)
    if f == "opti_checklist":
        return R._opti_checklist(d, man)
    since = req.get("since", 0.0)
    if f == "optiscaler":
        R._analyse_optiscaler(d, rep, since, man)
    elif f == "remix":
        R._analyse_remix(d, rep, since, man)
    elif f == "uplift":
        R._analyse_uplift(rep, req["rtext"], d)
    elif f == "upstream":
        R._analyse_upstream(rep, req["rtext"])
    elif f == "standalone":
        R._analyse_standalone(rep, since, req.get("reshade_ran", False), d, man)
    else:
        raise KeyError(f)
    return rep_out(rep)


def routes_requests(base: Path, m: dict):
    from core import remix as _remix
    root = base / "routes"
    at = 1_790_000_000.0
    opti_logs = texts("opti")
    made_opti = [
        "[10:00:00.000] forwarder loaded\n[10:00:01.000] DlssNr_Dx12::Dispatch DLSS-NR cost: 7.41 ms total\n",
        "[10:00:00.000] DLSS-NR running at 1920x1080\n[10:00:05.000] DLSS-NR create failed 0x1\n",
        "[10:00:00.000] DlssNr.Enabled: true\n[10:00:00.100] DlssNr.DispatchInterval: 16 ms\n",
        "[10:00:00.000] DLSS-NR did not run: the upscaler could not restore state this frame\n"
        "[10:00:01.000] DlssNr_Dx12::State::ApplyFinishedColor DLSS-NR finished picture: 3600 frames\n",
        "[10:00:00.000] DLSS-NR refused by driver\n",
        "[10:00:00.000] DLSS-NR NR diagnostic: runtime module found but its path is unavailable\n",
        "[10:00:00.000] Vulkan is creating swapchain\n",
        "[10:00:00.000] DLSS-NR running at 1x1\n[10:00:01.000] Original present result: 887A0005\n"
        "[10:00:02] dlfgPresent present failed\n",
        "[10:00:00.000] Original present result: 80004002\n",
        "[10:00:00.000] Original present result: 00000000\n[10:00:01.000] DLSS-NR running at 1x1\n",
        "[10:00:00.000] DLSS-NR running at 1x1\n[10:00:01.000][12s: x] [writeMiniDump] Exception detected\n",
        "[10:00:00.000][12s: x] [writeMiniDump] Exception detected\n" + "line\n" * 50,
        "[10:00:00.000][3s: x] [writeMiniDump] Exception detected\n",
        "[10:00:00.000] nothing about it\nlibxess.dll not found!\n",
        "[10:00:00.000] dlssnr something\n",
        "[23:59:00.000] a\n[00:00:10.000] DLSS-NR running at 2x2\n",
        "[10:00:00.000] a\n[09:00:00.000] DLSS-NR running at 3x3\n[08:59:30.000] b\n",
        "[10:00:00.000] DLSS-NR skip: no motion\n[10:00:01.000] DLSS-NR elapsed: 6.72 ms total\n",
    ]
    mans = [None, {}, {"upscaler": "fsr", "api": "DX12", "proxy": "dxgi.dll", "files": ["dxgi.dll"]},
            {"upscaler": "xess", "api": "dx11"}, {"upscaler": 5, "files": ["nvngx.dll_dlssnr.dll"]}]
    ini_on = "[Log]\nLogToFile=true\n[DlssNr]\nEnabled=true\n[Other]\nEnabled=false\n"
    for i, lg in enumerate(opti_logs + made_opti):
        d = root / "opti" / str(i)
        touch(d / "OptiScaler.log", lg, at)
        touch(d / "OptiScaler.ini", ini_on if i % 2 else "")
        for man in mans:
            for since in (0.0, at - 1000, at + 1000):
                yield {"op": "routes.optiscaler", "dir": str(d), "rep": {}, "since": since,
                       "man": None if man is None else json.dumps(man), "machine": m}
        for c in cuts(lg):
            yield {"op": "routes.last_run", "text": c}
    # no log: proxy, ini, LogToFile, components, opti_build
    nolog = [
        ({"proxy": "dxgi.dll"}, {"dxgi.dll": "x", "OptiScaler.ini": ini_on}),
        ({"proxy": "dxgi.dll"}, {"dxgi.dll": "x", "OptiScaler.ini": "[Log]\nLogToFile=false\n"}),
        ({"proxy": "dxgi.dll"}, {"dxgi.dll": "x", "OptiScaler.ini": "  logtofile = TRUE\n"}),
        ({"proxy": "dxgi.dll"}, {"dxgi.dll": "x"}),
        ({"proxy": "dxgi.dll", "components": {"optiscaler": "display-filter"}}, {}),
        ({"proxy": "dxgi.dll", "components": {"optiscaler": "v0.7.9"}}, {}),
        ({"proxy": "dxgi.dll", "components": "x"}, {}),
        ({"opti_build": "wilsjo2"}, {}), ({"opti_build": "wilsjo2-mfg", "proxy": "winmm.dll"}, {}),
        ({"opti_build": "other"}, {}), ({}, {}),
        ({"proxy": "dxgi.dll", "files": ["dxgi.dll"], "exe": "Game.exe"}, {"dxgi.dll": "x"}),
    ]
    for i, (man, files) in enumerate(nolog):
        d = root / "nolog" / str(i)
        d.mkdir(parents=True, exist_ok=True)
        for n, body in files.items():
            touch(d / n, body)
        for when_ in (at - 10 ** 7, 1_789_910_800.0):
            touch(d / "dlss5-autopilot.json", "{}", when_)
            yield {"op": "routes.optiscaler", "dir": str(d), "rep": {}, "since": 0.0, "man": json.dumps(man),
                   "machine": m, "_w": when_}
            yield {"op": "routes.display_filter_window", "dir": str(d), "man": json.dumps(man), "_w": when_}
    for i, ini in enumerate(["[DlssNr]\nEnabled = True \n", "[dlssnr]\n\n  enabled=  0\n[X]\n",
                             "[DlssNr]\n[Next]\nEnabled=true\n", "nothing", None]):
        d = root / "chk" / str(i)
        d.mkdir(parents=True, exist_ok=True)
        if ini is not None:
            touch(d / "OptiScaler.ini", ini)
        if i == 2:
            touch(d / "nvngx_dlssnr.dll", "x")
            touch(d / "nvngx.dll_dlssnr.dll", "x")
        for man in mans[1:]:
            for drv in ("621.40", "600.10", None, "", "abc"):
                yield {"op": "routes.opti_checklist", "dir": str(d), "man": json.dumps(man),
                       "machine": dict(m, driver=drv)}
        if ini:
            for name in ("DlssNr", "dlssnr", "X", "Next", "Nope"):
                yield {"op": "routes.section", "text": ini, "name": name}
    for t in ("[A]\n\n\nx=1\n[B]\ny\n", "[A]   \nx\n", "[A]x\n", "[a]\r\nx\r\n[b]", "[A.B]\nq\n", "\n[A]"):
        for name in ("A", "a", "A.B", "B"):
            yield {"op": "routes.section", "text": t, "name": name}
    for default in ("Insert", "Home"):
        yield {"op": "routes.overlay_key", "default": default}
    for t in made_opti + ["libxess.dll not found!", "disabling FSR2 hooks! x", "", "FSR context created"]:
        for up in ("", "fsr", "xess", "x"):
            yield {"op": "routes.check_inputs", "text": t, "upscaler": up, "rep": {}}
        for ln in t.splitlines():
            yield {"op": "routes.is_note", "text": ln}
            yield {"op": "routes.one_frame", "text": ln}
    # remix
    rlogs = texts("remix") + [
        "[DLSS-NR] Loaded .trex\\nvngx_dlssnr.dll\n[DLSS-NR] Snippet initialized\n"
        "[DLSS-NR] Created the Neural Uplift feature (id 18, preset 0) at 1920x1080\n",
        "[DLSS-NR] Created the X feature (id 18, preset 2)\n",
        "NVIDIA DLSS-NR snippet loaded from x\nNVIDIA DLSS-NR evaluated (count=12)\nNVIDIA DLSS-NR evaluated (count=7)\n",
        "nvngx_dlssnr.dll could not be loaded: because\nnvngx_dlssnr.dll not found\n",
        "NVIDIA DLSS-NR skipped: no depth\r\n", "NVIDIA DLSS-NR inactive: off\n", "NVIDIA DLSS-NR snippet loaded from y\n",
        "[DLSS-NR] something\n", "nothing at all\n", "",
    ]
    rmans = [{}, {"remix": {"key": "rtx.neuralUplift.enable", "conf": "rtx.conf"}, "components": {"remix_runtime": "x"}},
             {"remix": {"key": "rtx.neuralRendering.enable", "conf": "C:\\nope\\rtx.conf"}}, {"remix": "x"},
             {"remix": {"conf": 5}}, {"components": "y", "remix": {}}]
    for fl in ("", "uplift", "neural", "gone", "nodlssnr"):
        d = root / "remix" / (fl or "plain")
        if fl != "gone":
            body = b"MZ" + b"\0" * 64 + (_remix.PREFIX.get(fl, "").encode("ascii") if fl in _remix.PREFIX else b"")
            touch(d / ".trex" / "d3d9.dll", body)
            if fl != "nodlssnr":
                touch(d / ".trex" / "nvngx_dlssnr.dll", "x")
        else:
            d.mkdir(parents=True, exist_ok=True)
        touch(d / "rtx.conf", "rtx.neuralUplift.enable = True\n")
        for j, lg in enumerate(rlogs):
            lp = d / _remix.LOG
            if lg:
                touch(lp, lg, at)
            elif lp.exists():
                lp.unlink()
            for man in rmans:
                for since in (0.0, at - 100, at + 1000):
                    yield {"op": "routes.remix", "dir": str(d), "rep": {}, "since": since, "man": json.dumps(man),
                           "_j": j}
    # uplift and upstream from ReShade.log
    rlist = texts("reshade")
    up_made = [
        "Uplift 2.0.0 registered (build 5)\n[Uplift] warning: OtherNR is loaded and runs NR too\n",
        "Uplift 1.7.0 (32-bit) registered\nNVIDIA's DLSS loaded nvngx_dlssnr.dll from the game's folder\n",
        "Uplift 1 registered\nnvngx_dlssnr.dll not found next to x\n",
        "Uplift 1 registered\n[Uplift] error: Vulkan device lost while NR ran.\n",
        "Uplift 1 registered\nNR running: 0 frames with x in 5 s\nNR running: 600 frames with VORT motion in 60 s of a 61 s run\n",
        "NR diagnostic: enabled Vulkan evaluation recorded\n", "NR ran on the game's frame (D3D12, 64-bit)\n",
        "Uplift 1 registered\nUplift's 64-bit helper could not start: x\n", "Uplift could not start on this device\n",
        "Uplift 1 registered\nEnabled set to 1 in ReShade.ini\n", "Uplift 1 registered\n", "",
        "[NRPRE] settings loaded: enabled=1\n[NRPRE] hook 1 on NVSDK_NGX_D3D12_EvaluateFeature: OK\n"
        "[NRPRE] CreateFeature id=18 -> res=0x00000001\n[NRPRE] HB #5 x finalvalid=1 erfail=1 grfail=0 passthru=3 net=960x540\n",
        "[NRPRE] settings loaded: enabled=0\n", "[NRPRE] settings loaded: enabled=1\n",
        "[NRPRE] settings loaded: enabled=1\n[NRPRE] hook 1 on NVSDK_NGX_D3D12_EvaluateFeature: OK\n"
        "[NRPRE] hook 2 on NVSDK_NGX_D3D12_EvaluateFeature: OK\n[NRPRE] CreateFeature id=18 -> res=0xBAD00001\n",
        "[NRPRE] hook 1 on NVSDK_NGX_D3D12_EvaluateFeature: OK\n[NRPRE] CreateFeature id=18 -> res=0xBAD00001\n"
        "[NRPRE] 2b: snippet route\n[NRPRE] HB #1 a meas=0.0 valid=1 b fromgame=0\n[NRPRE] HB #2 x finalvalid=0 erfail=0 grfail=0 passthru=0\n",
        "[NRPRE] hook 1 on NVSDK_NGX_D3D12_EvaluateFeature: OK\n[NRPRE] HB #9 x finalvalid=1 erfail=0 grfail=0 passthru=0\n"
        "[NRPRE] resetting state (new device)\n",
        "[NRPRE] hook 1 on NVSDK_NGX_D3D12_EvaluateFeature: OK\n[NRPRE] resetting state (swapchain recreated)\nExiting\n",
        "[NRPRE] settings loaded: enabled=1\n[NRPRE] hook 1 on NVSDK_NGX_D3D12_EvaluateFeature: OK\n"
        "[NRPRE] eval feat=18 render_subrect=960x540 x Output=1920x1080\n",
        "[NRPRE] hook 1 on NVSDK_NGX_D3D12_EvaluateFeature: OK\n[NRPRE] DIAG tick=1 run=5 skip=0\n",
        "[NRPRE] HB #1 a meas=1.2.3 valid=1 b fromgame=0\n",
    ]
    ud = root / "upl"
    touch(ud / "ReShade.ini", "[Uplift]\nEnabled=on\n")
    for t in rlist + up_made:
        for d in (None, str(ud), str(root / "upl-none")):
            yield {"op": "routes.uplift", "rep": {}, "rtext": t, "dir": d}
        yield {"op": "routes.upstream", "rep": {}, "rtext": t}
    # GITC-Uplift 2.0.0+: NR off at start unless [Uplift] StartEnabled=1
    held = "[Uplift] NR starts disabled: Enabled was 1 in ReShade.ini and StartEnabled is off\n"
    up2 = ["Uplift 2.1.0 registered (build 5)\n" + held,
           "Uplift 2.1.0 registered (build 5)\n" + held + "[Uplift] Hotkey: NR enabled\n",
           "Uplift 2.1.0 registered (build 5)\n" + held + "[Uplift] Hotkey: NR disabled\n",
           "Uplift 2.1.0 registered (build 5)\nEnabled set to 1 in ReShade.ini\n" + held,
           "Uplift 2.1.0 registered (build 5)\n" + held + "Enabled set to true in ReShade.ini\n",
           "Uplift 1.8.0 registered\n" + held + "NR running: 60 frames with x in 5 s\n",
           "Uplift v10.0 registered\n", "Uplift 02 registered\n", "Uplift 0002.1 registered\n",
           "Uplift x2 registered\n", "Uplift ٢.0 registered\n", "Uplift 1.9 registered\nHotkey: NR enabled\n",
           "Uplift 99999999999999999999999 registered\n", "Uplift 2.0.0 (32-bit) registered\nHotkey: NR disabled\n",
           held]
    up_dirs = [None, str(ud), str(root / "upl-none")]
    for i, ini in enumerate(["[Uplift]\nEnabled=0\nStartEnabled=1\n", "[Uplift]\nEnabled=0\nStartEnabled= TRUE \n",
                             "[Uplift]\nStartEnabled=0\n", "[uplift]\nstartenabled=1\nEnabled=1\n",
                             "[Uplift]\nStartEnabled=\n", "[Uplift]\nStartEnabled=on\n"]):
        touch(root / f"upl2_{i}" / "ReShade.ini", ini)
        up_dirs.append(str(root / f"upl2_{i}"))
    for t in up2:
        for d in up_dirs:
            yield {"op": "routes.uplift", "rep": {}, "rtext": t, "dir": d}
    # standalone
    sa_made = [
        "x attached; requested profile=sRGB\nrequired private runtime dependency missing\n",
        "a\nNGX core: no _nvngx.dll found\n",
        "same-frame VORT optical flow\non-present frame 1: x\non-present frame 2: y\nstandalone contract ready: NR=1\n",
        "zero-motion guides\nstandalone contract ready: c\n",
        "fallback guides\nDLSS-G runtime unavailable\nnative presentation initialization failed at x: hr=1\n",
        "falling back to real frames DLSS-G off\nwaiting for a valid shared frame\nstandalone pipeline FAILED at stage 3\n",
        "frame generation disabled\n", "only attached\n",
        "old session\n p attached; requested profile=a\n new attached; requested profile=b\non-present frame 9: q\n",
    ]
    sa = Path(m["standalone_log"])
    sd = root / "sa"
    touch(sd / "reshade-shaders" / "Shaders" / "DLSS5_AIO_Feed.fx", "x")
    smans = [None, {}, {"files": ["reshade-shaders/Shaders/DLSS5_AIO_Feed.fx", "reshade-shaders\\Shaders\\vort_Motion.fx"]},
             {"files": ["reshade-shaders/Shaders/DLSS5_AIO_Feed.fx"]}, {"files": 5}]
    for j, t in enumerate(texts("standalone") + sa_made + [""]):
        if t:
            touch(sa, t, at)
        elif sa.exists():
            sa.unlink()
        for man in smans:
            for since in (0.0, at + 1000):
                for rr in (False, True):
                    for d in (None, str(sd)):
                        yield {"op": "routes.standalone", "rep": {}, "since": since, "reshade_ran": rr, "dir": d,
                               "man": None if man is None else json.dumps(man), "machine": m, "_j": j}


def _game(v):
    if not isinstance(v, dict):
        return None
    from core import games as _games
    gm = _games.Game(v.get("name"), Path(v.get("folder") or ""))
    gm.exe = Path(v["exe"]) if v.get("exe") else None
    gm.bitness = v.get("bitness")
    for k in ("api", "api_why", "kind"):
        if v.get(k) is not None:
            setattr(gm, k, v[k])
    return gm


def _crash(v):
    if not isinstance(v, dict):
        return None
    from core import wincrash as _wc
    return _wc.Crash(**v)


def _body(f: str, req: dict):
    from core.diagnose import body as B
    t = req.get("text", "")
    man = json.loads(req["man"]) if req.get("man") is not None else None
    if man is not None and not isinstance(man, dict):
        raise AttributeError("man")
    if f == "reshade_excerpt":
        return B._reshade_excerpt(t, req.get("n", 25), req.get("budget", 1500))
    if f == "keyed_lines":
        kind = {"opti": B._opti_kind, "feed": B._feed_kind}.get(req["kind"], B._standalone_kind)
        return B._keyed_lines(t, kind, req.get("n", 20), req.get("budget", 900), req.get("width", 200))
    if f == "kinds":
        return [B._standalone_kind(t), B._opti_kind(t), B._feed_kind(t)]
    if f == "last_lines":
        return B._last_lines(t, req.get("n", 15), None, req.get("width", 200))
    if f == "block":
        return B._block(req["title"], req["lines"], req.get("budget", 900))
    if f == "their_provider":
        return B._their_provider(Path(req["dir"]), req["prov"], man)
    if f == "dlss_record_root":
        r = B._dlss_record_root(Path(req["dir"]), req.get("game_root"))
        return None if r is None else str(r)
    if f == "presence":
        return B._presence(Path(req["dir"]), man, req["route"], req.get("game_root"))
    if f == "tool_log_lines":
        from types import SimpleNamespace
        return B._tool_log_lines(t, SimpleNamespace(name=req["game_name"]), req["dir"], req.get("n", 15))
    if f == "has_dial":
        return B._has_dial(_game(req.get("game")), req["route"])
    if f == "work_area":
        return B._work_area(Path(req["dir"]) if req.get("dir") is not None else None, req["route"],
                            _game(req.get("game")))
    if f == "contract":
        return B._contract(Path(req["dir"]) if req.get("dir") is not None else None, req["route"])
    if f == "said_started":
        return B.said_started(t)
    if f == "event_line":
        return B.event_line(_crash(req.get("crash")))
    if f == "event_module":
        return B.event_module(t)
    if f == "refused_reason":
        return B.refused_reason(Path(req["dir"]))
    if f == "anticheat_named":
        return B.anticheat_named(Path(req["dir"]), req.get("folder"))
    if f == "answered":
        rep = rep_in(req.get("rep"))
        return rep_out(B.answered(rep, req["started"], req["presence"], req["kind"], req["event"], req["protected"],
                                  req["anticheat"]))
    if f == "start_lines":
        return B._start_lines(_game(req.get("game")))
    if f == "issue_url":
        return list(B.issue_url(req["repo"], req["title"], req["body"], req.get("limit", 7800), req.get("pasted", True)))
    if f == "issue_body":
        rep = rep_in(req["rep"]) if req.get("rep") is not None else None
        return B.issue_body(req["version"], req["gpu_name"], req.get("sm"), req["driver"], _game(req.get("game")),
                            req["route"], rep, req["tail"], req["log_path"], req.get("dir"),
                            req.get("last_error", ""), req.get("session_error", ""), req.get("answers"),
                            _crash(req.get("crash")))
    raise KeyError(f)


def body_requests(base: Path, m: dict):
    root = base / "body"
    for t in texts("reshade") + HOSTILE:
        for c in cuts(t)[:2]:
            yield {"op": "body.reshade_excerpt", "text": c}
        yield {"op": "body.reshade_excerpt", "text": t, "n": 5, "budget": 300}
        yield {"op": "body.reshade_excerpt", "text": t, "n": 0, "budget": 100}
    for key, kind in (("standalone", "standalone"), ("opti", "opti"), ("feed", "feed")):
        for t in texts(key) + HOSTILE:
            yield {"op": "body.keyed_lines", "text": t, "kind": kind}
            yield {"op": "body.keyed_lines", "text": t, "kind": kind, "n": 3, "budget": 200, "width": 40}
            yield {"op": "body.keyed_lines", "text": t, "kind": kind, "n": 0, "budget": 0}
            for ln in t.splitlines()[:40]:
                yield {"op": "body.kinds", "text": ln}
            yield {"op": "body.last_lines", "text": t, "n": 5}
            yield {"op": "body.last_lines", "text": t, "n": 0, "width": 10}
    for ln in ("Original present result:  80004002", "Original present result: 0000000a", "Original present result:\t\tABCDEF12x",
               "Original present result: 8000400", "x Original present result: 0 Original present result: 9AAAAAAA",
               "12 ms", "1ms", "3 msx", "finished picture: 5", "a present FAILED b", "DLSS-NR DlssNr.X: 1"):
        yield {"op": "body.kinds", "text": ln}
    for lines, budget in (([], 900), (["a", "b"], 900), (["x" * 50, "y" * 50], 60), (["\u00e9" * 30], 10), (["a\nb"], 0),
                          (["abc"], 1)):
        yield {"op": "body.block", "title": "T", "lines": lines, "budget": budget}
    # presence / their_provider / dlss record
    at = 1_790_000_000.0
    g = root / "Game" / "Binaries" / "Win64"
    touch(g / "dxgi.dll", "x")
    touch(g / "dlss5-feed.addon64", "x")
    touch(g / "ReShade.ini", "[RenoDX.DLSS5]\nNeuralUplift=0\n")
    touch(g / "reshade-shaders" / "Shaders" / "DLSS5_Feed.fx", "x")
    touch(g / "reshade-shaders" / "Other" / "lumenite_Kernel.fx", "x")
    touch(g / "reshade-shaders" / "Shaders" / "DLSS5_AIO_Feed.fx", "x")
    touch(g / "d3dcompiler_47.dll.dlss5-off", "x")
    touch(g / "Game_dxgi.log", "x", at + 100)
    touch(g / "Game_d3d11.log", "x", at - 1000)
    touch(g / "nvngx_dlss.dll.dlss5-autopilot-backup", "x")
    touch(g / "sub" / "nvngx_dlssd.dll", "x")
    touch(g / "dlss5-autopilot.json", "{}", at)
    touch(g / "OptiScaler.ini", "[DlssNr]\nWorkingScale=0.75\n")
    touch(g / "dlss5-feed.cfg", "work_resolution=0.5\n")
    rec = {"files": [{"path": "Binaries/Win64/nvngx_dlss.dll", "family": "dlss", "label": "3.7.10",
                      "original": "3.5.0", "written": "w"},
                     {"path": "x/nvngx_dlssg.dll", "family": "dlssg", "label": "", "written": "", "original": ""}]}
    touch(root / "Game" / "dlss5-dlss-update.json", json.dumps(rec))
    g2 = root / "Plain"
    touch(g2 / "d3dcompiler_47.dll", "x")
    touch(g2 / "dlss5-installer.json", "{}")
    trex = root / "Rmx"
    touch(trex / ".trex" / "d3d9.dll", b"MZ rtx.neuralRendering")
    touch(trex / ".trex" / "nvngx_dlssnr.dll", "x")
    touch(trex / "rtx.conf", "rtx.neuralRendering.enable = True\n")
    mans = [
        {}, {"proxy": "dxgi.dll", "files": ["dxgi.dll", "dlss5-feed.addon64", "x.addon32"], "provider": 3},
        {"proxy": "(vulkan layer)", "bitness": 32, "vr": True},
        {"proxy": "(vulkan layer)", "dxvk": True, "exe": "Game.exe", "files": ["dxgi.dll", "d3d11.dll"]},
        {"proxy": 5}, {"proxy": ["x"]}, {"provider": [1]}, {"provider": 3.0}, {"provider": "3"}, {"provider": 2},
        {"files": 7}, {"components": "x"},
        {"components": {"dlssd": "310.1", "dlss": "310.2", "remix_runtime": "lunks", "optiscaler": "v0.7"},
         "files": ["sub/nvngx_dlssd.dll", "nvngx_dlss.dll.dlss5-autopilot-backup",
                   "C:\\abs\\nvngx_dlss.dll.dlss5-autopilot-backup", "sub/nvngx_dlssd.dll.dlss5-autopilot-backup"],
         "opti_build": "wilsjo2"},
        {"own_fg": {"recipe": "sm89", "files": ["a.dll", "dxgi.dll", 5, "b", "c"]},
         "gpu_pref": [{"exe": "C:\\x\\Game.exe"}, 5, {"exe": 9}, {"exe": ""}]},
        {"own_fg": {"recipe": "r", "files": 5}, "gpu_pref": [{"exe": "C:\\x\\Game.exe"}]},
        {"gpu_pref": {"a": 1}}, {"gpu_pref": "abc"}, {"gpu_pref": 5},
        {"remix": {"key": "rtx.neuralRendering.enable", "conf": "rtx.conf"}},
        {"remix": {"key": 5}}, {"remix": {"key": "k", "conf": 5}}, {"remix": "x"},
        {"remix": {"key": "rtx.neuralUplift.enable", "conf": "C:\\nope\\rtx.conf"}},
        {"bitness": 32, "feed_helper": True, "files": ["reshade-shaders/Shaders/lumenite_Kernel.fx"], "provider": 3},
    ]
    for man in mans:
        ms = json.dumps(man)
        for d in (g, g2, trex, root / "none"):
            for route in ("feeder", "standalone", "remix", "optiscaler", "uplift", "native", "bridge", "amd", "",
                          "foveated"):
                for lay in ([True, True], [True, False], [False, False]):
                    if lay != [True, True] and route not in ("feeder", ""):
                        continue
                    yield {"op": "body.presence", "dir": str(d), "man": ms, "route": route,
                           "machine": dict(m, layer=lay, reaches_elevated=route == "feeder")}
            yield {"op": "body.presence", "dir": str(d), "man": ms, "route": "feeder",
                   "game_root": str(root / "Game"), "machine": m}
        for prov in ("lumenite_Kernel.fx", "vort_Motion.fx", "DLSS5_Feed.fx"):
            yield {"op": "body.their_provider", "dir": str(g), "prov": prov, "man": ms}
    for d, gr in ((g, None), (g, str(root / "Game")), (g2, str(root)), (root / "none", None), (Path("C:\\"), None)):
        yield {"op": "body.dlss_record_root", "dir": str(d), "game_root": gr}
    # answered
    presences = [[], ["- Binaries/Win64/nvngx_dlss.dll: present (updated on the dlss page to 3.7.10; the game's own 3.5.0 kept beside it)",
                      "- sub/nvngx_dlssd.dll: MISSING (swapped to 310.1; the game's own is backed up)", "x"]]
    reps = [
        {"verdict": "Working.", "findings": [["ok", "Other ReShade add-ons are loaded: Luma.addon64", ""],
                                             ["info", "Open the overlay and check the tab", "x"],
                                             ["info", "x", "press F2 to see the panel"]]},
        {"verdict": "Inconclusive - x", "findings": [["warn", "You said the game x", ""],
                                                     ["bad", "Neural rendering was switched on, but", ""],
                                                     ["info", "a", "the graphics menu"]]},
        {"verdict": "Not run yet, or OptiScaler did not load."}, {"verdict": "Not started since the install - x"},
        {"verdict": "OptiScaler is not in the game folder"}, {"verdict": ""},
        {"verdict": "The bridge attached and delivered no frame", "findings": [
            ["bad", "Another DLSS hook was loaded beside ours: Swapper", ""]]},
    ]
    for r in reps:
        for started in ("", "yes / no / it closed itself", "It Closed Itself", "never started", "yes", "it never started?"):
            for ev_ in ("", "Game.exe faulted in C:/x/y z.dll 0xC0000005", "Game.exe faulted in nvwgf2umx.dll"):
                for prot in ("", "the process is protected"):
                    for ac in ("", " GameGuard "):
                        for kind in ("game", "video"):
                            for pres in presences:
                                yield {"op": "body.answered", "rep": r, "started": started, "presence": pres,
                                       "kind": kind, "event": ev_, "protected": prot, "anticheat": ac}
    for t in ("", "yes / no", "NEVER STARTED", "closed itself", "x"):
        yield {"op": "body.said_started", "text": t}
    for t in ("Game.exe faulted in C:\\x\\y.dll 0xC0000005", "faulted in a b.dll", "faulted in x.dll 0x1\n", "nothing",
              "a faulted in  /p/q.dll   ", "faulted in \n"):
        yield {"op": "body.event_module", "text": t}
    for c in (None, {"when": "w", "exe": "G.exe", "module": "m.dll", "code": "0x1", "provider": "p"},
              {"when": "w", "exe": "G.exe", "module": "", "code": "", "provider": ""},
              {"when": "", "exe": "", "module": "m", "code": "", "provider": ""}):
        yield {"op": "body.event_line", "crash": c}
    games_ = [None, {"name": "Game", "folder": str(root / "Game"), "exe": str(g / "Game.exe"), "bitness": 64,
                     "api": "DX11", "api_why": "imports d3d11.dll", "kind": "game"},
              {"name": "", "folder": str(root), "exe": None, "bitness": 32, "api": "dx11"},
              {"name": "V", "folder": str(root), "kind": "video", "bitness": None, "api": "?"}]
    for gm in games_:
        for route in ("feeder", "optiscaler", "bridge", "x"):
            yield {"op": "body.has_dial", "game": gm, "route": route}
            for d in (str(g), None, ""):
                yield {"op": "body.work_area", "game": gm, "route": route, "dir": d}
        for fl, el in (("", False), ("~ RUNASADMIN", True), ("HIGHDPIAWARE", False)):
            yield {"op": "body.start_lines", "game": gm, "machine": dict(m, start_flags=fl, elevated=el)}
    touch(root / "Br" / "dlss5-autopilot.json", '{"native_dlss": false}')
    touch(root / "Br2" / "dlss5-autopilot.json", '{"native_dlss": 0}')
    for d in (root / "Br", root / "Br2", root / "none"):
        for route in ("bridge", "feeder"):
            yield {"op": "body.contract", "dir": str(d), "route": route}
    yield {"op": "body.contract", "dir": None, "route": "bridge"}
    tail = ("=" * 70 + "\nold\n" + "=" * 70 + "\nscan steam: 5 found\nscan x: 1 found Game\n"
            + "inspected C:\\Body\\Game in 1.0s\nreal line\n" * 3)
    for name in ("", "Game", "nope"):
        for d in ("", str(root / "Game")):
            for n in (15, 2, 0):
                yield {"op": "body.tool_log_lines", "text": tail, "game_name": name, "dir": d, "n": n}
    rec_p = Path(m["record"])
    for d in (g, g2):
        touch(rec_p, json.dumps({os.path.normcase(str(d)): {"at": at + 10, "refused": "access denied"}}))
        yield {"op": "body.refused_reason", "dir": str(d), "machine": m, "_r": 1}
    ac = root / "AC"
    touch(ac / "GameGuard" / "GameMon.des", "x")
    touch(ac / "EasyAntiCheat" / "x.dll", "x")
    for d, fo in ((ac, None), (ac, str(root)), (g, None), (root / "none", None)):
        yield {"op": "body.anticheat_named", "dir": str(d), "folder": fo}
    body = "line one\n" + "\u00e9\u4e2d" * 2000 + "\n" + "x\n" * 400
    for title in ("T", "a  b\tc " * 40, "\u4e2d" * 200):
        for b_ in ("short", body, "x" * 9000, "\n" * 3000):
            for lim in (7800, 300, 60):
                for pasted in (True, False):
                    yield {"op": "body.issue_url", "repo": "https://github.com/a/b", "title": title, "body": b_,
                           "limit": lim, "pasted": pasted}


def issue_body_req(d, route, rep, m, game=None, answers=None, crash=None, last_error="", session_error="", tail=""):
    return {"op": "body.issue_body", "version": "2.1.1", "gpu_name": "NVIDIA GeForce RTX 4060 Ti", "sm": 89,
            "driver": "621.40", "game": game, "route": route, "rep": rep, "tail": tail, "log_path": "C:\\x\\autopilot.log",
            "dir": d, "last_error": last_error, "session_error": session_error, "answers": answers, "crash": crash,
            "machine": m}


API_RE = __import__("re").compile(r"(DX8|DX9|DX10|DX11|DX12|Vulkan|OpenGL)")


def _replay_inputs(text: str):
    """What verdict_check._answer feeds the replay, from one report."""
    import re as _re
    logs = replay_report._blocks(text)
    head = replay_report._header(text)
    route = head.get("route", "feeder")
    exe = head.get("exe", "Game.exe")
    api, bitness = "DX12", 64
    if "arch/api" in head:
        mm = API_RE.search(head["arch/api"])
        if mm:
            api = mm.group(1)
        if "32-bit" in head["arch/api"]:
            bitness = 32
    state = replay_report.folder_state(text)
    d = replay_report.build(route, api, exe, logs, bitness, state=state,
                            extra_manifest=replay_report.finished(text))
    from core import video as _video
    kind = "video" if _video.PLAYER_EXE.lower() in head.get("exe", "").lower() else "game"
    ev_ = _re.search(r"^- windows event: (.+?) at [\d-]+ [\d:]+ UTC\s*$", text, _re.M)
    ref = _re.search(r"^- DLL list: refused - (.+?)\s*$", text, _re.M)
    ac = _re.search(r"^- anti-cheat: (.+?)\s*$", text, _re.M)
    acs = ac.group(1) if ac else ""
    if not acs:
        from core import anticheat as _ac
        exe_n = Path(head.get("exe", "") or "").name
        acs = (_ac.match(exe_n) or "") if exe_n else ""
    game = {"name": head.get("game") or "Game", "folder": str(d), "exe": str(d / Path(exe).name),
            "bitness": bitness, "api": api, "api_why": "", "kind": kind}
    args = {"last_error": replay_report.last_error(text), "started": replay_report.started(text),
            "presence": replay_report.presence(text), "kind": kind,
            "event": ev_.group(1).strip() if ev_ else "", "refused": ref.group(1) if ref else "",
            "anticheat": acs, "game": game, "route": route}
    return d, args


def _machine_of(text: str, d: Path) -> dict:
    """The answers replay_report.machine() patches in, read back."""
    from core import gpu as _gpu, watch as _watch, wincrash as _wc
    with replay_report.machine(text, d):
        m = {"standalone_log": str(model.STANDALONE_LOG), "layer": list(model._layer_state({})),
             "user_data_roots": [str(x) for x in model._user_data_roots()], "name_clash": None,
             "reaches_elevated": False, "start_flags": _wc.start_flags(""), "elevated": bool(_wc.elevated()),
             "driver": _gpu.driver_version(), "record": str(_watch.RECORD), "installs": [],
             "other_standalone": [], "crash": None, "now": 0.0}
    return m


def _replay_answer(req: dict):
    import copy
    from core.diagnose import body as B
    text = Path(req["report"]).read_text(encoding="utf8", errors="replace").replace("\r\n", "\n")
    d = Path(req["dir"])
    a = req["args"]
    with replay_report.machine(text, d):
        rep = diagnose.analyse(d, a["last_error"])
        first = rep_out(rep)
        ans = B.answered(copy.deepcopy(rep), a["started"], a["presence"], a["kind"], a["event"], a["refused"],
                         a["anticheat"])
        body = B.issue_body("2.1.1", "NVIDIA GeForce RTX 4060 Ti", 89, "621.40", _game(a["game"]), a["route"], rep,
                            "", "C:\\x\\autopilot.log", str(d), a["last_error"], "",
                            {"started": a["started"], "happened": "x"}, None)
    return {"analyse": first, "answered": rep_out(ans), "body": body}


def _chain(f: str, req: dict):
    from core.diagnose import chain as C
    if f == "replay":
        return _replay_answer(req)
    if f == "analyse":
        return rep_out(diagnose.analyse(Path(req["dir"]), req.get("last_error", "")))
    if f == "addon_voices":
        return C._addon_voices(req["text"], req.get("route", ""))
    raise KeyError(f)


def chain_requests(base: Path, m: dict, only: str = ""):
    import shutil
    for rp in sorted(REPORTS.glob("*.txt")):
        n = rp.stem.lstrip("0") or rp.stem
        if only and n != only:
            continue
        text = rp.read_text(encoding="utf8", errors="replace").replace("\r\n", "\n")
        d, args = _replay_inputs(text)
        try:
            mm = _machine_of(text, d)
            yield {"op": "chain.replay", "dir": str(d), "args": args, "report": str(rp), "machine": mm, "_n": n}
        finally:
            shutil.rmtree(d, ignore_errors=True)
    for t in texts("reshade")[:80]:
        for route in ("", "uplift", "feeder"):
            yield {"op": "chain.addon_voices", "text": t, "route": route}


def chain_fixture_requests(base: Path, m: dict):
    """analyse() over hand-built folders: the record's own branches, the
    no-log reader, and hostile records."""
    root = base / "chain"
    at = 1_790_000_000.0
    rlog = ("10:00:00:000 [1] | INFO | Initializing crosire's ReShade version '6.4'\n"
            "10:00:01:000 [1] | INFO | Registered add-on \"DLSS 5 Neural Rendering\" v1.0\n"
            "10:00:01:500 [1] | INFO | Registered add-on \"DLSS 5 Swapper\" v2\n"
            "10:00:02:000 [1] | INFO | CreateSwapChain\n")
    flog = ("10:00:00.000 dlss5-feed 1.18.0 attached.\n10:00:01.000 [feed] DLSS5_Feed.fx technique found\n"
            "10:00:02.000 [feed] frame 1 delivered\n10:00:03.000 [feed] stopped: the 64-bit host went away -- x\n")
    cases = {
        "empty": ({}, None, {}),
        "crashed": ({}, None, {}),
        "norecord": ({"dlss5-feed.addon64": "x"}, None, {}),
        "norecord_opti": ({"OptiScaler.ini": "[Log]\nLogToFile=true\n"}, None, {}),
        "diskfull": ({}, {"complete": False, "notes": ["install stopped: the drive ran out of space", 5]}, {}),
        "rolled": ({}, {"complete": False, "notes": ["rolled back: nothing of this install was left in the folder",
                                                     "install stopped: the drive ran out of space"]}, {}),
        "stopped": ({}, {"complete": False, "notes": ["install stopped: a reason."]}, {}),
        "uninst": ({}, {"complete": False, "notes": ["uninstall left 2 files"]}, {}),
        "badnotes": ({}, {"complete": False, "notes": [1, 2]}, {}),
        "strnotes": ({}, {"complete": False, "notes": "uninstall left x"}, {}),
        "intnotes": ({}, {"complete": False, "notes": 7}, {}),
        "unfinished": ({"a.dll": "x"}, {"complete": False, "files": ["a.dll", "b.dll", 5, "c", "d", "e"]}, {}),
        "feeder_nolog": ({"dxgi.dll": "x", "dlss5-feed.addon64": "x"},
                         {"path": "feeder", "proxy": "dxgi.dll", "exe": "Game.exe",
                          "files": ["dxgi.dll", "dlss5-feed.addon64", "reshade-shaders/Shaders/DLSS5_Feed.fx"]}, {}),
        "proxy_gone": ({"dlss5-feed.addon64": "x"}, {"path": "feeder", "proxy": "dxgi.dll"}, {}),
        "layer_nolog": ({"d3d9.dll": "x", "Game_d3d9.log": "x"},
                        {"path": "feeder", "proxy": "(vulkan layer)", "dxvk": "2.4", "exe": "Game.exe",
                         "bitness": 32, "files": ["d3d9.dll"]}, {}),
        "launcher": ({"dxgi.dll": "x", "Launcher.exe": "MZ", "Game.exe": "MZ"},
                     {"path": "native", "proxy": "dxgi.dll", "exe": "Launcher.exe", "files": ["dxgi.dll"]}, {}),
        "gl": ({"opengl32.dll": "x"}, {"path": "native", "proxy": "opengl32.dll", "exe": "G.exe"}, {}),
        "native_logs": ({"dxgi.dll": "x", "ReShade.log": rlog, "dlss5-feed.log": flog,
                         "ReShade.ini": "[RenoDX.DLSS5]\nNeuralUplift=1\n"},
                        {"path": "native", "proxy": "dxgi.dll", "exe": "Game.exe"}, {}),
        "feeder_logs": ({"dxgi.dll": "x", "ReShade.log": rlog.replace("Neural Rendering", "Feed 1.18"),
                         "dlss5-feed.log": flog}, {"path": "feeder", "proxy": "dxgi.dll", "exe": "Game.exe",
                                                  "tool": "1.5.0"}, {}),
        "remix": ({".trex/d3d9.dll": "MZ"}, {"path": "remix", "remix": {"key": "k"}}, {}),
        "opti": ({"OptiScaler.log": "[10:00:00.000] DLSS-NR running at 1x1\n", "ReShade.log": rlog},
                 {"path": "optiscaler", "proxy": "dxgi.dll"}, {}),
        "badpath": ({"dxgi.dll": "x"}, {"path": 5, "proxy": 7}, {}),
        "listman": ({"dxgi.dll": "x"}, None, {"raw": "[1, 2]"}),
        "nanman": ({"dxgi.dll": "x"}, None, {"raw": '{"path": "feeder", "bitness": NaN, "files": 3}'}),
        "standalone": ({"standalone-dlssnr.addon64": "x", "nvngx.dll": "x"},
                       {"path": "standalone", "proxy": "dxgi.dll", "files": ["standalone-dlssnr.addon64"]}, {}),
    }
    # a feeder crash with no stack: what to try names only the work area
    # this game has (64-bit D3D11: the control; 32-bit D3D11: the cfg key;
    # everything else: none)
    crashlog = flog.replace("[feed] frame 1 delivered\n",
                            "### CRASH RECORDED ###\n  exception 0xC0000005 x; last doing: evaluating\n")
    for tag, extra in (("dx11_64", {"api": "DX11", "bitness": 64}), ("dx11_32", {"api": "DX11", "bitness": 32}),
                       ("dx12", {"api": "DX12", "bitness": 64}), ("dxvk", {"api": "DX11", "bitness": 64, "dxvk": "2.4"}),
                       ("helper", {"api": "dx11", "bitness": 32, "feed_helper": True})):
        cases[f"feedcrash_{tag}"] = ({"dxgi.dll": "x", "ReShade.log": rlog.replace("Neural Rendering", "Feed 1.18"),
                                      "dlss5-feed.log": crashlog},
                                     {"path": "feeder", "proxy": "dxgi.dll", "exe": "Game.exe", **extra}, {})
    # the amd route: dlssnr-amd.log's words (read from the 0.1.1m1 binaries)
    amd_rs = {"dxgi.dll": "x", "dlssnr_amd.addon64": "x", "dlssnr-amd.ini": "x"}
    amd_op = {"dxgi.dll": "x", "OptiScaler.ini": "x", "dlssnr-amd.ini": "x"}
    amd_man = {"path": "amd", "proxy": "dxgi.dll", "exe": "Game.exe", "bitness": 64,
               "files": ["dxgi.dll", "dlssnr_amd.addon64", "dlssnr-amd.ini"]}
    amd_logs = {
        "loaded": "[nr] ReShade add-on loaded from C:\\g (build 7)\n",
        "ran": "[nr] ReShade add-on loaded\n[nr] last 10 s: 600 evaluations ran NR, 3 passed the frame "
               "through (3 x Cannot run: x); ok\n",
        "session": "[nr] session: 12 evaluations ran NR, 0 passed the frame through\n",
        "d3d12": "[d3d12] last 10 s: 4 frames ran NR on the D3D12 passthrough, 0 recorded without NR\n",
        "stopped": "[nr] session: 12 evaluations ran NR, 0 passed\nNot running: the game's presents could not be followed\n",
        "zero": "[nr] last 10 s: 0 evaluations ran NR, 9 passed the frame through (Cannot run: y); z\n",
        "huge": "[nr] session: 99999999999999999999999 evaluations ran NR\n",
        "unidigit": "[nr] session: ٣ evaluations ran NR\n",
        "overlay": "NR on 1920x1080, network 960x544, 2 passes, 4.10 ms (network 3.00)\n"
                   "DLSS5_Feed: Frames: 120 with NR, 3 without\n",
        "aco": "[nr] vulkan-1.dll is loaded\nthis GPU (RDNA3) runs NR as ACO's machine code only, and ACO Mode is off.\n",
        "cannot": "OptiScaler plugin\nCannot run: no Vulkan 1.3 device...\n",
        "unknown": "something else\n",
    }
    for k, t in amd_logs.items():
        cases[f"amd_{k}"] = ({**amd_rs, "dlssnr-amd.log": t}, amd_man, {})
        cases[f"amdop_{k}"] = ({**amd_op, "dlssnr-amd.log": t}, dict(amd_man, bitness=32), {})
    cases["amd_nolog"] = (amd_rs, amd_man, {})
    # VR headset mode (3.0 gate): no proxy, ReShade only through OpenXR
    hs_man = {"path": "feeder", "proxy": "", "exe": "Game.exe", "bitness": 64, "api": "DX11",
              "vr": True, "vr_headset": True, "files": ["dlss5-feed.addon64"]}
    cases["headset"] = ({"dlss5-feed.addon64": "x"}, hs_man, {})
    cases["headset_exe"] = ({"dlss5-feed.addon64": "x", "Game.exe": "MZ"}, hs_man, {})
    cases["headset_novr"] = ({"dlss5-feed.addon64": "x"}, dict(hs_man, vr=False), {})
    cases["headset_proxy"] = ({"dlss5-feed.addon64": "x", "dxgi.dll": "x"}, dict(hs_man, proxy="dxgi.dll"), {})
    cases["amd_rslog"] = ({**amd_rs, "ReShade.log": rlog}, amd_man, {})
    cases["amdop_optilog"] = ({**amd_op, "OptiScaler.log": "x"}, amd_man, {})
    cases["amd_crash"] = ({**amd_rs, "dlssnr-amd-crash.dmp": "x", "dlssnr-amd.log": "x"}, amd_man, {})
    cases["amd_norecord"] = ({**amd_rs, "dlssnr-amd.log": amd_logs["ran"]}, None, {})
    cases["amd_hand"] = ({**amd_rs, "dlssnr-amd-install.txt": "x"}, None, {})
    # the in-game probe's heartbeat (core/probe.py), tied to the launch
    from datetime import datetime, timezone

    def iso(t):
        return datetime.fromtimestamp(t, timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"

    def hb(started=at + 30, **kw):
        d = {"probe": "dlss5-probe", "probe_version": "0.4.0", "reason": "shutdown", "api": "d3d11",
             "presents": 500, "reshade_presents": 500, "effect_frames": 480,
             "techniques_enabled": ["DLSS5_Feed.fx:DLSS5_Feed"], "started_utc": iso(started),
             "last_present_utc": iso(started + 20), "bench_state": "idle", "bench_msg": ""}
        d.update(kw)
        return json.dumps({k: v for k, v in d.items() if v is not None})
    feed_man = {"path": "feeder", "proxy": "dxgi.dll", "exe": "Game.exe", "files": ["dxgi.dll"]}
    nat_man = {"path": "native", "proxy": "dxgi.dll", "exe": "Game.exe", "files": ["dxgi.dll"]}
    ans = {"user_verdict": "works", "user_verdict_utc": iso(at + 40), "user_note": 'fine "really"'}
    for k, (body, man) in {
        "drawing": (hb(**ans), feed_man),
        "drawing_native": (hb(techniques_enabled=None), nat_man),
        "noframes": (hb(presents=0, effect_frames=0), nat_man),
        "nofeed": (hb(techniques_enabled=["SMAA.fx:SMAA"]), feed_man),
        "fxoff": (hb(effect_frames=0), feed_man),
        "old": (hb(started=at - 100), feed_man),
        "skew": (hb(started=at - 1.5, presents=0), feed_man),
        "vram": (hb(vram_used_mb=7400, vram_budget_mb=8000, user_verdict="not_working",
                    user_verdict_utc=iso(at + 41)), nat_man),
        "vram_ok": (hb(vram_used_mb=4000, vram_budget_mb=8000), nat_man),
        # 3.0 gate: "never" only after a shutdown; 'work area' only where shown
        "noframes_live": (hb(presents=0, effect_frames=0, reason="tick"), nat_man),
        "noframes_noreason": (hb(presents=0, effect_frames=0, reason=None), nat_man),
        "vram_feed64": (hb(vram_used_mb=7400, vram_budget_mb=8000),
                        dict(feed_man, api="DX11", bitness=64)),
        "vram_feed32": (hb(vram_used_mb=7400, vram_budget_mb=8000),
                        dict(feed_man, api="DX11", bitness=32)),
        "vram_opti": (hb(vram_used_mb=7400, vram_budget_mb=8000), dict(nat_man, path="optiscaler")),
        "garbage": ("{bad", feed_man),
        "nostart": (hb(started_utc=None), feed_man),
        "unknown": (hb(presents=None), feed_man),
        "norecord": (hb(), None),
    }.items():
        cases[f"probe_{k}"] = ({"dxgi.dll": "x", "dlss5-probe.json": body}, man, {})
        cases[f"probe_rlog_{k}"] = ({"dxgi.dll": "x", "dlss5-probe.json": body, "ReShade.log": rlog}, man, {})
    # Dalga G: a route stacked on the game's own DLSS 5 (Streamline beside
    # the exe, the plugin alone, ours on the record), and CheekyFoveatedDLSS
    # beside it with its NR on, off and unsaid
    loader = "MZ CheekyHost_Start CheekyBootstrap_Status"
    cini = "CheekyFoveatedDLSS/CheekyFoveatedDLSS.ini"
    for k, extra in {
        "nr_sl": {"sl.interposer.dll": "x", "nvngx_dlssnr.dll": "x"},
        "nr_plugin": {"sl.dlss_nr.dll": "x"},
        "nr_ours": {"sl.interposer.dll": "x", "nvngx_dlssnr.dll": "x", "_ours": 1},
        "cheeky_on": {"dxgi2.dll": "x", "CheekyFoveatedDLSS/CheekyFoveatedDLSSHost.dll": "x",
                      cini: "[CheekyFoveatedDLSS]\nNrEnabled=1\n", "_cheeky": 1},
        "cheeky_off": {"CheekyFoveatedDLSS/CheekyFoveatedDLSSHost.dll": "x",
                       cini: "[CheekyFoveatedDLSS]\nNrEnabled=0\n"},
        "cheeky_unsaid": {"version.dll": loader},
        "both": {"sl.dlss_nr.dll": "x", "version.dll": loader, cini: "[CheekyFoveatedDLSS]\nNrEnabled=1\n"},
    }.items():
        files = {f: b for f, b in extra.items() if not f.startswith("_")}
        man = dict(feed_man, files=["dxgi.dll"] + (["nvngx_dlssnr.dll"] if "_ours" in extra else []))
        if "_cheeky" in extra:
            files["dxgi.dll"] = loader
        for log in ("none", "rlog", "working"):
            lf = dict(files)
            if log != "none":
                lf["ReShade.log"] = rlog.replace("Neural Rendering", "Feed 1.18")
            if log == "working":
                lf["dlss5-feed.log"] = flog.replace("[feed] stopped: the 64-bit host went away -- x\n", "")
            cases[f"stack_{k}_{log}"] = (lf, man, {})
    # the foveated route: CheekyFoveatedDLSS's logs (format strings read from
    # the v0.7.0 binaries)
    fov_files = {"dxgi.dll": loader, "CheekyFoveatedDLSS/CheekyFoveatedDLSSHost.dll": "x",
                 "nvngx_dlssnr.dll": "x", cini: "[CheekyFoveatedDLSS]\nNrEnabled=1\n"}
    fov_man = {"path": "foveated", "proxy": "dxgi.dll", "exe": "Game.exe", "bitness": 64,
               "files": ["dxgi.dll", "CheekyFoveatedDLSS\\CheekyFoveatedDLSSHost.dll", "nvngx_dlssnr.dll"]}
    made = ("FEATURE_CREATE end route=sl feature=1(DLSS) count=1 result=0x00000000 handle=0000 elapsed_ms=3\n")
    fov_logs = {
        "nolog": {},
        "loader_only": {"CheekyFoveatedDLSS-Loader.log": "dxgi2.dll loaded; forwarding its exports\n"},
        "bootstrap": {"CheekyFoveatedDLSS-Loader.log": "x\nCheeky: cannot locate bootstrap DLL.\n"},
        "toolong": {"CheekyFoveatedDLSS-Loader.log": "CHEEKY: Bootstrap path is too long.\r\n"},
        "host_only": {"CheekyFoveatedDLSS/CheekyFoveatedDLSS-Host.log": "STARTUP stage=host begin\n"},
        "made": {"CheekyFoveatedDLSS-Loader.log": "x\n", "CheekyFoveatedDLSS/CheekyFoveatedDLSS-Standalone.log": made},
        "made_beside": {"CheekyFoveatedDLSS-Standalone.log": "  " + made + "\x0b tail"},
        "made_failed": {"CheekyFoveatedDLSS/CheekyFoveatedDLSS-Host.log": made
                        + "D3D12 canonical evaluate FAILED seq=4 view=0 result=0x887A0005\n"},
        "failed_only": {"CheekyFoveatedDLSS/CheekyFoveatedDLSS-Host.log":
                        "D3D12 canonical evaluate FAILED seq=4\u2028" + "x" * 300 + "\n"},
        "bad0b": {"CheekyFoveatedDLSS/CheekyFoveatedDLSS-Standalone.log":
                  "D3D12 canonical create view=0 feature=1 result=0xBAD0000B handle=0\n" + made},
        "two": {"CheekyFoveatedDLSS/CheekyFoveatedDLSS-Host.log":
                made + "Another Cheeky integration is loaded. Keep one Cheeky integration and restart the game.\n"},
        "create_fail": {"CheekyFoveatedDLSS/CheekyFoveatedDLSS-Host.log": made.replace("0x00000000", "0x80004005")},
        "nonascii": {"CheekyFoveatedDLSS/CheekyFoveatedDLSS-Host.log": "\u00d6 " * 150 + made},
    }
    for k, logs in fov_logs.items():
        cases[f"fov_{k}"] = ({**fov_files, **logs}, fov_man, {})
        cases[f"fov_ver_{k}"] = ({**{("version.dll" if f == "dxgi.dll" else f): b for f, b in fov_files.items()},
                                  **logs}, dict(fov_man, proxy="version.dll"), {})
    cases["fov_norecord"] = ({**fov_files, **fov_logs["made"]}, None, {})
    cases["fov_rslog"] = ({**fov_files, "ReShade.log": rlog}, fov_man, {})
    tb = ('  File "C:\\x\\core\\installer.py", line 5, in install\n'
          'core.net.Unreachable: github.com: [WinError 10061] connection refused\n')
    sa = Path(m["standalone_log"])
    touch(sa, "x attached; requested profile=sRGB\non-present frame 1: a\n", at + 100)
    for name, (files, man, extra) in cases.items():
        d = root / name
        d.mkdir(parents=True, exist_ok=True)
        for f, body in files.items():
            touch(d / f, body, at + 50)
        if man is not None:
            touch(d / "dlss5-autopilot.json", json.dumps(man), at)
        elif extra.get("raw"):
            touch(d / "dlss5-autopilot.json", extra["raw"], at)
        for le in ("", tb):
            for mm in (m, dict(m, layer=[False, False], name_clash="C:\\x.json"),
                       dict(m, layer=[True, False], reaches_elevated=True),
                       dict(m, start_flags="~ RUNASADMIN", elevated=True), dict(m, other_standalone=["C:\\o"])):
                yield {"op": "chain.analyse", "dir": str(d), "last_error": le, "machine": mm}
    # Hogwarts' layout: the exe under Phoenix\Binaries\Win64, Streamline under
    # the root's Engine\Plugins (GITC-Uplift #14)
    sl = "Engine/Plugins/Runtime/Nvidia/StreamlineCore/Binaries/ThirdParty/Win64"
    for k, nr in (("hog", True), ("hog_none", False)):
        g = root / k
        d = g / "Phoenix" / "Binaries" / "Win64"
        d.mkdir(parents=True, exist_ok=True)
        touch(g / sl / "sl.interposer.dll", "x", at)
        if nr:
            touch(g / sl / "nvngx_dlssnr.dll", "x", at)
        touch(d / "dxgi.dll", "x", at + 50)
        touch(d / "ReShade.log", rlog.replace("Neural Rendering", "Feed 1.18"), at + 50)
        touch(d / "dlss5-autopilot.json", json.dumps(feed_man), at)
        yield {"op": "chain.analyse", "dir": str(d), "last_error": "", "machine": m}
    # the report's file list and log excerpt on the foveated route
    for name in cases:
        if name.startswith("fov_") and not name.startswith("fov_ver_"):
            yield issue_body_req(str(root / name), "foveated", None, m)
    yield issue_body_req(str(root / "fov_made"), "amd", None, m)
    # the amd route's excerpt and file list, and the headset-mode line
    for name in cases:
        if name.startswith(("amd_", "amdop_")):
            yield issue_body_req(str(root / name), "amd", None, m)
        elif name.startswith("headset"):
            yield issue_body_req(str(root / name), "feeder", None, m)


def requests(base: Path, games: list[Path]):
    m = machine(base)
    yield from layer_requests(base, m)
    yield from helper_requests(base)
    yield from process_requests(base, m)
    yield from live_requests(base)
    yield from evidence_basic_requests(base)
    yield from evidence2_requests(base, m, games)
    yield from routes_requests(base, m)
    yield from body_requests(base, m)
    yield from chain_fixture_requests(base, m)
    yield from chain_requests(base, m)


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
# The Python twins of the port's fixes, patched in for py_fixed only. Each
# name is replaced in every core.diagnose module that bound it, because the
# package's star imports copy the functions into each module.

def _rebind(name, new):
    old = getattr(evidence, name, None) or getattr(B_mod(), name)
    mods = [m for k, m in list(sys.modules.items()) if k == "core.diagnose" or k.startswith("core.diagnose.")]
    hit = [m for m in mods if getattr(m, name, None) is old]
    for m in hit:
        setattr(m, name, new(old))

    def undo():
        for m in hit:
            setattr(m, name, old)
    return undo


def B_mod():
    from core.diagnose import body
    return body


def _fx_meas():
    from core.diagnose import routes as R

    def safe(x=0.0):
        try:
            return float(x)
        except ValueError:
            return float("nan")
    R.float = safe

    def undo():
        del R.float
    return undo


def _fx_record():
    def new(old):
        def m(install_dir):
            d = old(install_dir)
            if isinstance(d, dict):
                d = dict(d)
                if d.get("files") and not isinstance(d["files"], list):
                    d["files"] = []
                b = d.get("bitness")
                if isinstance(b, str) and b.strip() in ("32", "64"):
                    d["bitness"] = int(b.strip())
            return d
        return m
    return _rebind("_manifest", new)


def _fx_presence():
    def new(old):
        def p(install_dir, man, route, game_root=None):
            if isinstance(man, dict):
                man = dict(man)
                if not isinstance(man.get("proxy"), str):
                    man.pop("proxy", None)
                if not isinstance(man.get("components"), dict):
                    man.pop("components", None)
                rx = man.get("remix")
                if not isinstance(rx, dict):
                    man.pop("remix", None)
                else:
                    rx = dict(rx)
                    for k in ("key", "conf"):
                        if not isinstance(rx.get(k), str):
                            rx.pop(k, None)
                    man["remix"] = rx
            return old(install_dir, man, route, game_root)
        return p
    return _rebind("_presence", new)


def _fx_modules():
    undo = []
    for name in ("_starter_verdict", "_not_drawing_yet"):
        def new(old):
            def f(*a, **k):
                a = list(a)
                i = 5 if old.__name__ == "_starter_verdict" else 4
                if isinstance(a[i], bool):
                    a[i] = None
                return old(*a, **k)
            return f
        undo.append(_rebind(name, new))
    return lambda: [u() for u in undo]


TWINS = [("diagnose-meas", _fx_meas), ("diagnose-files", _fx_record), ("body-presence", _fx_presence),
         ("diagnose-modules", _fx_modules)]


def _with(fixes, req):
    undo = [f() for _, f in fixes]
    try:
        return py_answer(req)
    finally:
        for u in reversed(undo):
            u()


def py_fixed(req):
    ans = _with(TWINS, req)
    orig = py_answer(req)
    if ans == orig:
        return None
    for fid, f in TWINS:
        if _with([(fid, f)], req) != orig:
            return {"id": fid, "ans": ans}
    return {"id": "+".join(t[0] for t in TWINS), "ans": ans}


def FIXED(base):
    m = machine(base)
    root = base / "fixround"
    out = []
    # diagnose-meas: core/ fails the whole diagnosis on a malformed heartbeat
    hb = "[NRPRE] HB #1 meas={} valid=1 fromgame=0\n"
    out.append({"id": "diagnose-meas", "req": {"op": "routes.upstream", "rep": {}, "rtext": hb.format("1.2.3")},
                "py": {"err": "ValueError"},
                "rs": py_answer({"op": "routes.upstream", "rep": {}, "rtext": hb.format("0.5")})})
    # diagnose-files: a record whose "files" is a number - analyse() raised
    rec = {"path": "feeder", "proxy": "dxgi.dll", "exe": "Game.exe"}
    for name, files in (("files5", 5), ("filestrue", True)):
        d = root / name
        touch(d / "dxgi.dll", b"x")
        touch(d / "dlss5-autopilot.json", json.dumps(dict(rec, files=files)))
        same = root / (name + "-none")
        touch(same / "dxgi.dll", b"x")
        touch(same / "dlss5-autopilot.json", json.dumps(rec))
        want = py_answer({"op": "chain.analyse", "dir": str(same), "last_error": "", "machine": m})
        out.append({"id": "diagnose-files", "req": {"op": "chain.analyse", "dir": str(d), "last_error": "",
                                                   "machine": m},
                    "py": {"err": "TypeError"}, "rs": json.loads(json.dumps(want).replace(
                        json.dumps(str(same))[1:-1], json.dumps(str(d))[1:-1]))})
    # body-presence: a proxy that is not text lost the whole file list
    d = root / "pres"
    touch(d / "dlss5-feed.addon64", b"x")
    pres = {"op": "body.presence", "dir": str(d), "route": "feeder", "machine": m}
    out.append({"id": "body-presence", "req": dict(pres, man=json.dumps({"proxy": 5, "files": ["dlss5-feed.addon64"]})),
                "py": {"err": "TypeError"},
                "rs": py_answer(dict(pres, man=json.dumps({"files": ["dlss5-feed.addon64"]})))})
    out.append({"id": "body-presence", "req": dict(pres, route="remix", man=json.dumps({"remix": "k"})),
                "py": {"err": "AttributeError"},
                "rs": py_answer(dict(pres, route="remix", man=json.dumps({})))})
    # diagnose-modules: "modules": true printed "had True modules"
    st = root / "Starter"
    touch(st / "Launch.exe", b"MZ")
    sreq = {"op": "evidence.starter", "dir": str(st), "man": json.dumps({"exe": "Launch.exe"}), "rep": {},
            "running": "Launch.exe", "when": "at 10:00", "graphics": "[]", "machine": m}
    py_true = py_answer(dict(sreq, modules="true"))
    assert "had True modules" in json.dumps(py_true), py_true
    out.append({"id": "diagnose-modules", "req": dict(sreq, modules="true"), "py": py_true,
                "rs": py_answer(dict(sreq, modules="null"))})
    return out
