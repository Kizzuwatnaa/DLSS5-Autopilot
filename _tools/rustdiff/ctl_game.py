r"""core/ui/ctl_game.py's GameControl against rust/crates/ctl_game.

One question is a script: a few games, the answers every core call gives
(in order; the last one repeats), the answers the window gives (ask, file
pickers, watch_on, ...), and a list of steps (enter a game, set a setting,
press install, ...). Both sides play it against the REAL controller:

- Python: core.ui.ctl_game.GameControl mixed into a fake App whose shell,
  root, queue and threads are recorders (jobs run in place, or are held
  until "release"); every core module ctl_game reaches is replaced by a
  recording stub, except the pure tables and functions (dlss.LABELS/fit/
  quirks/driver_warning/CONFLICTS, optiscaler/feedcfg/reshade_ini tables,
  ownfg labels and recorded(), sources.feeder_key, gpu.tier_note,
  anticheat.swap_message, games.emu_api, community.game_class,
  verdicts.outcome, installer.record_lost/_proxy_name), which run for real
  on both sides.
- Rust: the same through the Core and View traits.

Compared: every core call with its arguments and every callback it fired,
every write/redraw/dialog/timer/job, the queue messages handled, the
exceptions raised, and after each step a snapshot of everything the page
reads (fields, shown/changed/choices/auto for every row, opts(), labels).
The folders' own logs (ReShade.log, OptiScaler.log, the record's files)
are read for real: fixtures in the scratch folder, and this machine's game
folders read-only.
"""
from __future__ import annotations

import dataclasses
import json
import sys
import threading
import traceback
import types
from pathlib import Path

from core.ui import ctl_game as cg
from core import (anticheat, autopilot, benchmark, clip, community, dlss, feedcfg, games, gpu, installer, net,
                  optiscaler, ownfg, probe, reshade_ini, setcode, sharecard, sources, update, video)
import core
from core.diagnose import model as dmodel
from core import diagnose as real_diag

from .games import game_of

KEYS30 = ["probe", "nr_off", "hud_untouched", "vr_headset", "fps_cap", "highlight_protect", "hp_strength",
          "hp_threshold", "look_tone", "look_skin", "look_mask", "launch_args",
          "fov_scale", "fov_preset", "fov_passes", "fov_foveated",
          "own_dlssnr", "own_optiscaler", "own_reshade", "own_feeder"]
KEYS = ["bits", "exe", "route", "api", "opti_proxy", "provider", "reshade_proxy", "renodx", "dlssnr", "dlss",
        "keep_dlss", "dlssd", "workres", "preset", "hdr", "nr_preset", "nr_style", "nr_passes", "fg", "feeder",
        "feed_helper", "opti_build", "own_fg", "own_fg_forget", "dxvk", "mfg", "overlay_key", "vr", "remix_swap",
        "gpu_pref", "target_fps"] + KEYS30
TB = "Traceback (most recent call last):\n"


class NS(types.SimpleNamespace):
    def add(self, level, title, detail=""):
        self.findings.append(NS(level=level, title=title, detail=detail))


def jv(x):
    if isinstance(x, NS):
        return {k: jv(v) for k, v in vars(x).items()}
    if isinstance(x, games.Game):
        return game_arg(x)
    if isinstance(x, BaseException):
        return [type(x).__name__, str(x)]
    if dataclasses.is_dataclass(x) and not isinstance(x, type):
        return {f.name: jv(getattr(x, f.name)) for f in dataclasses.fields(x)}
    if isinstance(x, Path):
        return str(x)
    if isinstance(x, (list, tuple)):
        return [jv(v) for v in x]
    if isinstance(x, dict):
        return {str(k): jv(v) for k, v in x.items()}
    return x


def game_arg(x):
    """A game as a core call's argument: every field (ctl_game's gj)."""
    def p(v):
        return str(v) if v else None
    return {"name": str(x.name), "dir": str(x.install_dir), "folder": str(x.folder), "exe": p(x.exe),
            "bitness": x.bitness, "api": x.api, "api_why": x.api_why, "api_detected": x.api_detected,
            "source": x.source, "candidates": [str(c) for c in x.candidates or []], "error": x.error,
            "emu": getattr(x.emu, "key", None) if x.emu else None, "install_root": p(x.install_root),
            "kind": x.kind, "exe_warning": x.exe_warning}


def norm(x):
    """A Python traceback's frames are not the port's: keep its last line."""
    if isinstance(x, str) and x.startswith(TB):
        return TB + x.strip().splitlines()[-1] + "\n"
    if isinstance(x, list):
        return [norm(v) for v in x]
    if isinstance(x, dict):
        return {k: norm(v) for k, v in x.items()}
    return x


def opts_of(d):
    if d is None:
        return None
    d = dict(d)
    if d.get("renodx_local"):
        d["renodx_local"] = Path(d["renodx_local"])
    return installer.Options(**d)


def ns(d):
    return None if d is None else NS(**d) if isinstance(d, dict) else d


def report(d):
    if not isinstance(d, dict):
        return d
    r = NS(**d)
    r.findings = [NS(**f) for f in d.get("findings") or []]
    return r


def outcome(d):
    d = dict(d or {})
    d["attempts"] = [autopilot.Attempt(**a) for a in d.get("attempts") or []]
    return autopilot.Outcome(**d)


CONV = {
    "dlss.detect": ns, "anticheat.detect": ns, "installer.install": ns, "wincrash.last_crash": ns,
    # repair and rollback hand back the same Report an install does
    "installer.repair": ns, "installer.rollback": ns,
    "autotune.measure": ns, "autotune.suggest": ns, "diagnose.analyse": report,
    "components.check": lambda v: [ns(x) for x in v] if isinstance(v, list) else v,
    "autopilot.run": outcome, "installer.options_from_manifest": opts_of, "profiles.load": opts_of,
    "profiles.save": lambda v: Path(v) if isinstance(v, str) else v,
    "prefs.find_renodx": lambda v: [Path(v[0]) if isinstance(v[0], str) else v[0]] + list(v[1:]) if isinstance(v, list) and v else v,
    "gpu.detect": lambda v: tuple(v) if isinstance(v, list) else v,
    "diagnose._opti_log": lambda v: Path(v) if isinstance(v, str) else v,
}
CALLBACKS = ("on_step", "on_prog", "on_log", "log")
EXC = {"InstallError": installer.InstallError, "RateLimited": sources.RateLimited,
       "Unavailable": sources.Unavailable, "OwnFgError": ownfg.OwnFgError,
       "BenchError": benchmark.BenchError, "CardError": sharecard.CardError}


class Harness:
    def __init__(self, req):
        self.rec = []
        self.answers = {k: [list(v), 0] for k, v in (req.get("core") or {}).items()}

    def r(self, *a):
        self.rec.append(jv(list(a)))

    def next(self, name):
        a = self.answers.get(name)
        if not a or not a[0]:
            return {"ret": None}
        x = a[0][min(a[1], len(a[0]) - 1)]
        a[1] += 1
        return json.loads(json.dumps(x))     # a fresh value each time, as a real call returns

    def cb(self, name, kind, a, fn):
        try:
            res = fn()
        except Exception as e:
            self.r("cb", name, kind, a, {"err": type(e).__name__})
            raise
        self.r("cb", name, kind, a, jv(res))
        return res

    def call(self, name, args, kw):
        cbs = {k: v for k, v in kw.items() if k in CALLBACKS}
        kw = {k: v for k, v in kw.items() if k not in CALLBACKS}
        if name == "autopilot.run":
            hooks, args = args[3], args[:3]
        if name.startswith("log."):
            rec = [jv(args[0])] if name == "log.exception" else [jv(a) for a in args]
        else:
            rec = [jv(a) for a in args] + ([jv(kw)] if kw else [])
        self.r("call", name, rec)
        ans = self.next(name)
        for ev in ans.get("events") or []:
            kind, a = ev[0], list(ev[1:])
            if name == "autopilot.run":
                base = args[1]
                if kind == "install":
                    o = self.cb(name, "options", a, lambda: hooks.options(base, a[0]))
                    self.cb(name, "install", [a[0], jv(o)], lambda: hooks.install(args[0], o))
                elif kind == "options":
                    self.cb(name, kind, a, lambda: hooks.options(base, a[0]))
                elif kind == "log":
                    self.cb(name, kind, a, lambda: hooks.log(*a))
                elif kind == "stop":
                    self.cb(name, kind, a, lambda: hooks.stop())
            else:
                fn = {"step": cbs.get("on_step"), "prog": cbs.get("on_prog")}.get(kind) or cbs.get("on_log") or cbs.get("log")
                self.cb(name, kind, a, lambda: fn(*a))
        if "raise" in ans:
            import builtins
            cls, msg = ans["raise"]
            raise (EXC.get(cls) or getattr(builtins, cls, None) or Exception)(msg)
        ret = ans.get("ret")
        if name == "games.enrich" and isinstance(ret, dict):
            for k, v in ret.items():         # enrich sets the game's fields in place
                setattr(args[0], k, v)
        conv = CONV.get(name)
        return conv(ret) if conv and ret is not None else ret


class Stub:
    def __init__(self, h, name, real=None, keep=(), consts=None, props=(), subs=None):
        self.__dict__.update(_h=h, _name=name, _real=real, _keep=set(keep), _consts=consts or {},
                             _props=set(props), **(subs or {}))

    def __getattr__(self, attr):
        if attr in self._keep:
            return getattr(self._real, attr)
        if attr in self._consts:
            return self._consts[attr]
        full = f"{self._name}.{attr}"
        if attr in self._props:
            return self._h.call(full, (), {})
        if full == "watch.Recorder":
            h = self._h

            def make(*a, **k):
                h.call(full, a, k)
                return types.SimpleNamespace(add=lambda *a2, **k2: h.call("watch.Recorder.add", a2, k2))
            return make
        return lambda *a, **k: self._h.call(full, a, k)


def stubs(h, lad=None):
    model = dmodel if not lad else types.SimpleNamespace(
        STANDALONE_LOG=Path(lad) / "RHI" / "Logs" / "standalone-dlssnr.log")
    S = lambda name, real=None, keep=(), **kw: Stub(h, name, real, keep, **kw)  # noqa: E731
    return {
        "anticheat": S("anticheat", anticheat, ("swap_message",)),
        "autopilot": S("autopilot", autopilot, ("Outcome", "Attempt", "Hooks")),
        "autotune": S("autotune"),
        "clip": S("clip", clip, ("DEFAULT_SECONDS",)),
        "community": S("community", community, ("game_class", "PAGE_URL", "route_name", "bench_words")),
        "components": S("components"),
        "diagnose": S("diagnose", real_diag, ("INFO", "BAD", "drop_never_ran", "FEED_LOG"),
                      consts={"TAIL_FEED": "TAIL_FEED", "TAIL_OPTI": "TAIL_OPTI", "model": model},
                      subs={"chain": S("diagnose.chain")}),
        "dlss": S("dlss", dlss, [n for n in dir(dlss) if n != "detect"]),
        "feedcfg": S("feedcfg", feedcfg, ("PRESETS", "HDR")),
        "games": S("games", games, ("XBOX_EXE_CHOSEN", "APIS", "emu_api")),
        "gpu": S("gpu", gpu, ("tier_note", "build_label", "AMD_ANSWER")),
        "gpupref": S("gpupref"),
        "installer": S("installer", installer, ("Options", "InstallError", "RESHADE_PROXIES", "_proxy_name",
                                                "record_lost", "OWN_KINDS", "OWN_NAMES", "OWN_ROUTES")),
        "log": S("log"),
        "net": S("net", net, ("ROLLED_BACK_NOTE", "STOP_NOTE"), consts={"CACHE": "<cache>"}),
        "optiscaler": S("optiscaler", optiscaler, ("NR_SCALE_DEFAULT", "NR_SCALE_MIN", "NR_SCALE_MAX", "NR_PRESETS",
                                                   "NR_STYLES", "NR_PASSES", "PROXY_NAMES", "BUILDS", "is_presr", "nr_presets", "NR_PRESET_SM", "PRESR", "PRESR_MFG")),
        "pe": S("pe"),
        "prefs": S("prefs"),
        "profiles": S("profiles"),
        "reengine": S("reengine"),
        "reshade_ini": S("reshade_ini", reshade_ini, ("PROVIDERS", "BUILTIN", "OVERLAY_KEYS")),
        "sources": S("sources", sources, ("feeder_key", "FEEDER_HDR_MIN", "RateLimited", "Unavailable"),
                     props=("last_fallback",)),
        "watch": S("watch"),
        "wincrash": S("wincrash"),
        "_mfg": S("mfg"),
        "ownfg": S("ownfg", ownfg, ("RECIPES", "label", "dests", "UNTRIED", "OwnFgError", "recorded")),
        "_time": S("time"),
        "update": update, "video": video,
        # 3.0: the pure readers run real, the disk and the game are calls
        "probe": S("probe", probe, ("state", "vram_line", "vram_tight", "user_answer", "STALE_S", "ADDONS")),
        "benchmark": S("benchmark", benchmark, ("summary", "share_fields", "measured", "DEFAULT_SECONDS",
                                                "BenchError", "PENDING", "available", "probe_failed", "ROUTES",
                                                "FAILED", "PICKED_UP_S", "parse_request", "REQUEST")),
        "setcode": S("setcode", setcode, ("encode", "decode", "normal", "CodeError", "NOT_A_CODE", "NEWER",
                                          "TYPO", "NO_ROUTE", "OUT_OF_RANGE")),
        "sharecard": S("sharecard", sharecard, ("CardError",)),
    }


class Page:
    def __init__(self, h, ans):
        object.__setattr__(self, "_h", h)
        object.__setattr__(self, "_ans", ans)

    def __setattr__(self, k, v):
        if k == "settings_open":
            self._h.r("open_settings")

    def paint_progress(self):
        self._h.r("paint_progress")
        return bool(self._ans.get("paint_progress", False))


def make_fake(h, req):
    va = dict(req.get("view") or {})
    queues = {k: list(va.get(k) or []) for k in ("ask", "ask_text", "pick_file", "pick_files")}
    timers = []
    held = []
    ids = [0]
    state = {"hold": False}

    def pop(k, d):
        return queues[k].pop(0) if queues[k] else d

    class Shell:
        def status(self, t):
            h.r("status", t)

        def busy(self, t=""):
            h.r("busy", t)

        def toggle_log(self, open_=None):
            h.r("toggle_log", open_)

        def ask(self, title, text, ok="ok", cancel="cancel", danger=False, accent=None):
            a = bool(pop("ask", True))
            h.r("ask", title, text, ok, cancel, danger, a)
            return a

        def ask_text(self, title, prompt, initial=""):
            a = pop("ask_text", None)
            h.r("ask_text", title, prompt, a)
            return a

        def error(self, title, text):
            h.r("error", title, text)

        def info(self, title, text):
            h.r("info", title, text)

    class Root:
        def after(self, ms, fn):
            ids[0] += 1
            timers.append((ids[0], fn))
            h.r("after", ms, fn.__name__, ids[0])
            return ids[0]

        def after_cancel(self, i):
            timers[:] = [t for t in timers if t[0] != i]
            h.r("after_cancel", i)

    class Fake(cg.GameControl):
        def __init__(self):
            self.q = types.SimpleNamespace(put=lambda m: queue.append(m))
            self.shell = Shell()
            self.root = Root()
            self.game_page = Page(h, va)
            self.busy = False
            self.verdicts = {}
            self.plans = {}
            self.sm = None

        def _sm(self):
            if self.sm is None:
                try:
                    _, self.sm = cg.gpu.detect()
                except Exception:
                    self.sm = None
            return self.sm

        def write(self, text, tag=""):
            h.r("write", text, tag)

        def refresh(self, page, soft=False):
            h.r("refresh", page, soft)

        def _on_log(self, payload):
            text, tag = payload if isinstance(payload, tuple) else (payload, "")
            self.write(text, tag)

        def forget_row(self, g):
            h.r("forget_row", None if g is None else str(g.name))

        def dlss_reread(self, g):
            h.r("dlss_reread", None if g is None else str(g.name))

        def remember_library(self):
            h.r("remember_library")

        def watch_refresh(self):
            h.r("watch_refresh")

        def check_stale(self):
            h.r("check_stale")

        def watch_on(self):
            a = bool(va.get("watch_on", False))
            h.r("watch_on", a)
            return a

        def offer_crash_report(self):
            h.r("offer_crash_report")

        def is_running(self, g):
            return bool(va.get("running", False))

        def remember_plan(self, g, plan, tried):
            h.r("remember_plan", str(g.name), list(plan), list(tried))

    queue = []

    def run_job(fn):
        try:
            fn()
        except Exception:
            pass        # a worker that dies posts nothing; threading prints it

    class Thread:
        def __init__(self, target, daemon=None):
            self.target = target

        def start(self):
            h.r("spawn", state["hold"])
            if state["hold"]:
                held.append(self.target)
            else:
                run_job(self.target)

    def browser(url):
        h.r("open_url", url)
        if isinstance(va.get("open_url"), str):
            raise RuntimeError(va["open_url"])

    def compare_show(root, d, name):
        h.r("open_compare", str(d), str(name))
        if isinstance(va.get("open_compare"), str):
            raise RuntimeError(va["open_compare"])

    def pick_file(title="", parent=None, filetypes=()):
        a = pop("pick_file", "")
        h.r("pick_file", title, [list(x) for x in filetypes], a)
        return a

    def pick_files(title="", parent=None, filetypes=()):
        a = pop("pick_files", [])
        h.r("pick_files", title, [list(x) for x in filetypes], a)
        return tuple(a)

    return Fake, queue, timers, held, state, Thread, browser, compare_show, pick_file, pick_files


JOB_ENDS = frozenset(("installed", "fail", "autopilot", "autofail", "removed", "preview", "components",
                      "diagnosed", "diagfail", "updated_all", "dlssdone", "updfail", "swap"))


def snapshot(c):
    def res(fn):
        try:
            return jv(fn())
        except Exception as e:
            return {"err": type(e).__name__}
    q = {}
    for k in KEYS:
        q[k] = [res(lambda: c.shown_setting(k)), res(lambda: c.changed(k)),
                res(lambda: [[v, s] for v, s in c.choices(k)]), c.auto_says(k)]
    labels = {}
    for o in (c.support.options if c.support else []):
        labels[str(o)] = res(lambda: c.route_label(o))
    g = c.game
    entry = getattr(c, "entry", None)
    e = None
    if isinstance(entry, dict):
        e = {}
        for k, v in entry.items():
            if k == "renodx_local":
                v = {str(kk): (str(p) if p is not None else None) for kk, p in v.items()}
            elif k == "installed_opt":
                v = jv(v) if v is not None else None
            e[k] = jv(v)
    pp = getattr(c, "_pass_plan", None)
    out = {
        "q": q, "labels": labels, "level": c.level(), "has_rr": c.has_rr(), "work_applies": c.work_applies(),
        "overlay_key": res(c.overlay_key), "target": c.target(), "profile_names": c.profile_names(),
        "game_class": c.game_class(), "opts": res(c.opts), "measured_for": res(lambda: c.measured_for(c.route)),
        "waiting": cg.waiting_verdict(c._last_diag),
        "rest_routes": c.rest_routes(), "rest_offer": res(c.rest_offer),
        "work_area_offer": res(c.work_area_offer), "compare_in_result": res(c.compare_in_result),
        "worked_offer": res(c.worked_offer), "clip_offer": res(c.clip_offer), "worked": jv(c._worked),
        "clipping": c.clipping,
        "game": None if g is None else {
            "name": str(g.name), "dir": str(g.install_dir), "exe": str(g.exe) if g.exe else None, "api": g.api,
            "api_why": g.api_why, "bitness": g.bitness, "cands": [str(x) for x in g.candidates or []],
            "warn": g.exe_warning},
        "route": c.route, "settings": jv(c.settings), "notes": jv(c.notes), "result": jv(c.result),
        "steps": jv(c.steps), "progress": jv(c.progress), "action": c.action, "busy": c.busy,
        "entering": c.entering, "launching": getattr(c, "launching", False), "profile": c.profile,
        "profile_extra": jv(c.profile_extra), "feeder_tags": jv(c.feeder_tags), "catalog": jv(c.catalog),
        "seen_exe": None if c.seen_exe is None else str(c.seen_exe), "target_fps": c.target_fps,
        "verdicts": jv(c.verdicts), "plans": jv(c.plans), "sm": c.sm, "why_full": c._why_full,
        "tier_full": c._tier_full, "job_game": None if c.job_game is None else str(c.job_game.name),
        "pass_plan": jv(pp), "stop": c._auto_stop, "community": jv(c._community),
        "others": jv(getattr(c, "others", None)), "others_for": getattr(c, "others_for", ""),
        "tune": jv(c._tune), "measured": jv(c._measured), "measured_rows": jv(c._measured_rows),
        "card_measured": jv(c._card_measured), "last_diag": jv(c._last_diag), "last_crash": jv(c._last_crash),
        "noted": sorted(c._noted_routes), "f10_said": jv(c._f10_said), "support": jv(c.support),
        "route_fit": {str(o): jv(v) for o, v in c.route_fit.items()}, "entry": e, "watcher": c._watcher is not None,
        # 3.0
        "bench": jv(c.bench), "builtin_ok": c._builtin_ok, "crash_guard": c._crash_guard,
        "probe_view": res(c.probe_view), "bench_view": res(c.bench_view), "bench_offer": res(c.bench_offer),
        "community_line": res(c.community_line), "site_url": res(c.site_url), "repair_offer": res(c.repair_offer),
        "rollback_offer": res(c.rollback_offer), "crash_offer_text": res(c.crash_offer_text),
        "share_offer": res(c.share_offer), "alt_proxy_offer": res(c.alt_proxy_offer),
        "alt_proxy_name": res(c.alt_proxy_name), "adapters_view": res(c.adapters_view),
        "untried_line": res(c.untried_line),
        "own_value": {k: res(lambda k=k: c.own_value(k)) for k in cg.OWN_ROWS},
        "launch_args": res(c.launch_args), "settings_code": res(c.settings_code),
        "group_changed": {k: res(lambda k=k: c.group_changed(k)) for k in ("setup", "picture", "look", "extras", "foveated")},
        "option_note": {k: res(lambda k=k: c.option_note(k))
                        for k in ("opti_build", "nr_preset", "preset", "nr_passes", "fps_cap")},
    }
    return out


def run(req):
    h = Harness(req)
    st = stubs(h, req.get("lad"))
    Fake, queue, timers, held, state, Thread, browser, compare_show, pick_file, pick_files = make_fake(h, req)
    import tkinter.filedialog as fd
    saved = {k: getattr(cg, k) for k in st}
    saved_misc = (cg.threading, cg.webbrowser, getattr(core, "vulkan", None), getattr(core, "compareui", None),
                  fd.askopenfilename, fd.askopenfilenames)
    gl = [game_of(x) for x in req.get("games") or []]
    snaps = []
    try:
        for k, v in st.items():
            setattr(cg, k, v)
        cg.threading = types.SimpleNamespace(Thread=Thread)
        cg.webbrowser = types.SimpleNamespace(open=browser)
        core.vulkan = Stub(h, "vulkan")
        core.compareui = types.SimpleNamespace(show=compare_show)
        fd.askopenfilename, fd.askopenfilenames = pick_file, pick_files
        c = Fake()
        try:
            c._game_init()
        except Exception as e:
            return {"init": {"err": type(e).__name__}, "rec": norm(h.rec)}
        init = req.get("init") or {}
        c.sm = init.get("sm")
        c.busy = bool(init.get("busy", False))
        if isinstance(init.get("verdicts"), dict):
            c.verdicts = dict(init["verdicts"])
        if init.get("plans") is not None:
            c.plans = init["plans"]

        def drain():
            # a timer that keeps itself going (a benchmark the probe never
            # answers polls forever) would never let the step end: at most
            # TIMERS_PER_DRAIN fire, the rest wait for the next step
            fired = 0
            while True:
                if queue:
                    kind, payload = queue.pop(0)
                    h.r("msg", kind)
                    handler = c._on_log if kind == "log" else getattr(c, f"_on_{kind}")
                    try:
                        handler(payload)
                    except Exception as e:
                        cg.log.exception(f"handling '{kind}'", e)
                        if kind in JOB_ENDS:
                            c.busy = False
                        c.write("!! internal error - see the log file (LOG)", "err")
                        c.offer_crash_report()
                        h.r("handler_error", kind, type(e).__name__)
                    continue
                if not timers or fired >= TIMERS_PER_DRAIN:
                    break
                fired += 1
                i, fn = timers.pop(0)
                h.r("timer", i, fn.__name__)
                fn()

        for step in req.get("steps") or []:
            h.r("step", step)
            op, a = step[0], step
            try:
                if op == "enter":
                    c.enter_game(gl[a[1]])
                elif op == "set":
                    c.set_setting(a[1], a[2])
                elif op == "route":
                    c.apply_route(a[1])
                elif op == "api":
                    c.set_api(a[1])
                elif op == "bits":
                    c.set_bitness(a[1])
                elif op == "exe":
                    c.set_exe(Path(a[1]))
                elif op == "reset":
                    c.reset_settings()
                elif op == "install":
                    c.install()
                elif op == "autopilot":
                    c.autopilot(a[1] if len(a) > 1 else None, a[2] if len(a) > 2 else True)
                elif op == "stop":
                    c.stop_autopilot()
                elif op == "uninstall":
                    c.uninstall()
                elif op == "start":
                    c.start_game()
                elif op == "preview":
                    c.preview()
                elif op == "versions":
                    c.check_versions()
                elif op == "compare":
                    c.compare()
                elif op == "folder":
                    c.open_folder()
                elif op == "pick_renodx":
                    c.pick_renodx()
                elif op == "pick_own_fg":
                    c.pick_own_fg()
                elif op == "forget_own_fg":
                    c.forget_own_fg()
                elif op == "load_profile":
                    c.load_profile(a[1])
                elif op == "save_profile":
                    c.save_profile()
                elif op == "delete_profile":
                    c.delete_profile()
                elif op == "diagnose":
                    c.diagnose()
                elif op == "apply_tune":
                    c.apply_tune()
                elif op == "rest":
                    c.autopilot_rest()
                elif op == "work_area":
                    c.try_work_area()
                elif op == "share":
                    c.share_result()
                elif op == "worked":
                    c.apply_worked()
                elif op == "clip":
                    c.record_clip()
                elif op == "use_seen":
                    c.use_seen_exe()
                elif op == "bench":
                    c.run_benchmark()
                elif op == "bench_cancel":
                    c.cancel_benchmark()
                elif op == "card":
                    c.make_card()
                elif op == "copy_code":
                    c.copy_code()
                elif op == "steam":
                    c.steam_shortcut()
                elif op == "copy_launch":
                    c.copy_launch(a[1])
                elif op == "paste_code":
                    c.paste_code(a[1] if len(a) > 1 else None)
                elif op == "site":
                    c.open_site()
                elif op == "pick_own":
                    c.pick_own(a[1])
                elif op == "clear_own":
                    c.clear_own(a[1])
                elif op == "alt_proxy":
                    c.use_alt_proxy()
                elif op == "repair":
                    c.repair()
                elif op == "rollback":
                    c.rollback()
                elif op == "nr_off_install":
                    c.install_nr_off()
                elif op == "launch_args":
                    c.edit_launch_args()
                elif op == "reset_group":
                    c.reset_group(a[1])
                elif op == "result":
                    c.result = a[1]
                elif op == "busy":
                    c.busy = a[1]
                elif op == "post_prog":
                    queue.append(("prog", (a[1], a[2])))
                elif op == "hold":
                    state["hold"] = a[1]
                elif op == "release":
                    jobs = list(held)
                    held.clear()
                    for j in jobs:
                        try:
                            j()
                        except Exception:
                            pass
                elif op == "fns":
                    g = gl[a[1]]
                    crash = NS(**a[2])
                    rep = report(a[3]) if len(a) > 3 and a[3] is not None else None
                    d = g.install_dir

                    def res(fn):
                        try:
                            return jv(fn())
                        except Exception as e:
                            return {"err": type(e).__name__}
                    said = cg.note_closing_fault(rep, crash)
                    h.r("fns", {
                        "epoch": float(cg.event_epoch(getattr(crash, "when", ""))),
                        "last": float(cg.last_log_write(d)), "start": float(cg.session_start(d)),
                        "this": cg.crash_is_this_session(crash, d), "folder": cg.fault_in_this_folder(crash, d),
                        "closing": res(lambda: cg.fault_while_closing(d, crash)),
                        "counts": res(lambda: cg.crash_counts(crash, d)),
                        "waiting": cg.waiting_verdict(rep), "crashed": cg.crashed_waiting(str(getattr(crash, "module", "") or "")),
                        "note": said, "rep": jv(rep), "stopped": cg._stopped_reason(g),
                        "seen": jv(c._seen_other_exe_for(g)),
                    })
                else:
                    raise LookupError(op)
            except Exception as e:
                h.r("raised", type(e).__name__)
            drain()
            snaps.append(snapshot(c))
        return {"rec": norm(h.rec), "snaps": norm(snaps)}
    finally:
        for k, v in saved.items():
            setattr(cg, k, v)
        cg.threading, cg.webbrowser = saved_misc[0], saved_misc[1]
        for name, v in (("vulkan", saved_misc[2]), ("compareui", saved_misc[3])):
            if v is None:
                core.__dict__.pop(name, None)
            else:
                setattr(core, name, v)
        fd.askopenfilename, fd.askopenfilenames = saved_misc[4], saved_misc[5]


def py_answer(req):
    req = json.loads(json.dumps(req))       # the controller mutates what it is handed
    try:
        if req["op"] == "script":
            return {"ok": json.loads(json.dumps(run(req)))}
        if req["op"] == "fns":
            rows = cg._route_rows(req.get("entry"))
            return {"ok": {
                "first_sentence": cg.first_sentence(req.get("text", ""), req.get("limit", 130)),
                "epoch": float(cg.event_epoch(req.get("text", ""))),
                "api_label": cg._api_label(req.get("text", "")),
                "rows": None if rows is None else [list(r) for r in rows],
                "session_start": float(cg.session_start(req.get("dir", ""))),
            }}
    except Exception as e:
        return {"err": type(e).__name__}
    return {"err": "unknown op"}



# ================================================================ the questions

ROUTES = ["feeder", "native", "optiscaler", "renodx", "upstream", "standalone", "remix", "bridge", "uplift", "foveated"]


def A(v):
    return [{"ret": v}]


def R(cls, msg):
    return [{"raise": [cls, msg]}]


SUPPORT = {"recommended": "feeder", "options": list(ROUTES), "native_dlss": True,
           "evidence": ["bin/nvngx_dlss.dll", "bin/nvngx_dlssd.dll", "x/sl.interposer.dll", "y"],
           "upscaler": "", "upscaler_evidence": [], "reason": "The feeder works best here. Second sentence; more.",
           "shared_from": ""}


def world(**over):
    w = {
        "prefs.get": A(""), "gpu.detect": A(["NVIDIA GeForce RTX 4060 Ti", 89]), "gpu.driver_version": A("621.40"),
        "gpu.no_dlss_here": A(None), "gpu.other_vendor": A(None), "gpu.hdr_on": A(False),
        "community.cached": A(None), "dlss.detect": A(SUPPORT),
        "anticheat.detect": A({"present": False, "summary": "", "found": ""}),
        "reengine.detected": A(False), "games._recorded_exe": A(None), "installer.wants_dxvk": A(False),
        "installer.check_supported": A([True, ""]), "diagnose._installed_at": A(0),
        "watch.last_sighting": A({}), "installer._previous_manifest": A({}), "mfg.applies": A([False, ""]),
        "prefs.find_renodx": A([None, []]), "ownfg.available": A([]),
        "installer.options_from_manifest": A(None),
        "installer.reliability": A(["stable", "It works here. Every time; mostly."]),
        "installer.other_ngx_hooks": A([]), "installer.plan": A(["reshade", "add-on"]),
        "reshade_ini.overlay_key_name": A("Home"), "community.fetch": A({"games": {}}),
        "community.for_game": A(None), "community.advice": A([]), "community.class_line": A(""),
        "community.driver_note": A(""), "community.measured_note": A(""),
        "sources.rhi_catalog": A({"renodx": [{"label": "4.60"}, {"label": "4.55"}], "renodx_sf": [{"label": "sf-2"}],
                                  "dlssnr": [{"label": "310.5"}, {"label": "310.9.16"}, {"label": "310.9.16-nvidia"}], "dlss": [{"label": "310.4"}],
                                  "dlssd": [{"label": "310.3 rr"}]}),
        "sources.feeder_releases": A([["v2.1.0", False], ["v2.2.0-beta.1", True], ["v0.14.0", False]]),
        "sources.last_fallback": A(""), "gpupref.hybrid": A(False), "games.api_override": A(None),
        "profiles.list_profiles": A(["mine"]), "profiles.is_builtin": A(False), "time.time": A(1700000000.5),
        "installer.install": A({"written": ["a", "b"], "notes": ["n1"], "warnings": [], "skipped": []}),
        "installer.uninstall": A(["x", "y", "z"]), "prefs.vulkan_games_or_none": A(None),
        "diagnose._manifest": A({}), "diagnose._opti_log": A(None), "diagnose.chain._other_standalone": A(False),
        "installer.last_failure": A(None), "autopilot.plan": A(["feeder", "native"]),
        "autopilot.may_start": A([True, ""]), "autopilot.plan_reasons": A([["feeder", "people say so"], ["native", ""]]),
        "autopilot.summary": A("it loaded on feeder"), "community.issue_url": A("https://example.invalid/new"), "autopilot.start": A([True, "launched through Steam"]),
        "autopilot.run": A({"attempts": [{"route": "feeder", "ours": ["dxgi.dll"]}], "ok": True, "installed": "feeder"}),
    }
    w.update(over)
    return w


TIMERS_PER_DRAIN = 25   # probe-ctl_game.rs drain() has the same
T0 = 1700000000          # 2023-11-14 22:13:20 UTC


def fixtures(base: Path):
    """Game folders in the scratch folder: logs, a record, exes."""
    from . import touch
    out = []
    a = base / "a"
    touch(a / "bin" / "game.exe", b"MZ")
    touch(a / "bin" / "other.exe", b"MZ")
    touch(a / "bin" / "nvngx_dlss.dll", b"x")
    touch(a / "bin" / "ReShade.log", "10:00:00:000 [1] start\nmid\n10:00:05:250 [1] more\n10:01:10:000 [1] last\n")
    touch(a / "bin" / "OptiScaler.log", "x\nReleaseFeature\nTryDestroyNGXParameters\n")
    touch(a / "bin" / "dlss5-autopilot.json", '{"path": "feeder", "files": ["dxgi.dll"]}')
    out.append({"name": "Alpha", "folder": str(a), "exe": str(a / "bin" / "game.exe"),
                "candidates": [str(a / "bin" / "game.exe"), str(a / "bin" / "other.exe")], "api": "DX11", "bitness": 64})
    b = base / "b"
    touch(b / "b.exe", b"MZ")
    touch(b / "OptiScaler.log", "start\nDLL_PROCESS_DETACH\n")
    big = "".join(f"{(i // 3600) % 24:02d}:{(i // 60) % 60:02d}:{i % 60:02d}:{i % 1000:03d} line {i}\n" for i in range(4000))
    touch(b / "ReShade.log", big)
    out.append({"name": "Beta", "folder": str(b), "exe": str(b / "b.exe"), "candidates": [str(b / "b.exe")],
                "api": "DX12", "bitness": 64})
    c = base / "c"
    touch(c / "c.exe", b"MZ")
    out.append({"name": "Gamma", "folder": str(c), "exe": str(c / "c.exe"), "api": "DX9", "bitness": 32})
    d = base / "d"
    touch(d / "d.exe", b"MZ")
    out.append({"name": "Delta", "folder": str(d), "exe": str(d / "d.exe"), "api": "Vulkan", "bitness": 64,
                "exe_warning": "protected"})
    e = base / "e"
    out.append({"name": "Eps", "folder": str(e), "exe": None, "api": "OpenGL", "bitness": None, "kind": "video"})
    f = base / "f"
    touch(f / "cemu.exe", b"MZ")
    out.append({"name": "Cemu", "folder": str(f), "exe": str(f / "cemu.exe"), "api": "DX12", "bitness": 64,
                "emu": "cemu", "api_detected": "DX12"})
    # 3.0: a game that ships DLSS 5 itself (Streamline's NR plugin), an
    # accented name for the site's address
    g = base / "g"
    touch(g / "Bin" / "g.exe", b"MZ")
    touch(g / "Bin" / "sl.dlss_nr.dll", b"x")
    touch(g / "Bin" / "sl.interposer.dll", b"x")
    out.append({"name": "Pok\u00e9mon Caf\u00e9: Edition!", "folder": str(g), "exe": str(g / "Bin" / "g.exe"),
                "api": "DX12", "bitness": 64})
    # every log dated to one moment, so a fault can be put a second after it
    import os
    for p in base.rglob("*"):
        if p.is_file():
            os.utime(p, (T0, T0))
    return out


def S(games, steps, core=None, view=None, init=None):
    return {"op": "script", "games": games, "steps": steps, "core": core or world(), "view": view or {},
            "init": init or {"sm": 89}}


def _settings_values():
    return {
        "provider": [3, 0, 5], "renodx": ["auto", "4.55", "local"], "dlssnr": ["auto", "310.5"],
        "dlss": ["auto", "310.4"], "dlssd": ["keep", "310.3 rr"], "keep_dlss": [False, True],
        "workres": [75, 40, 100], "preset": [0, 1], "hdr": [-1, 1], "nr_preset": [0, 2, 25, 4], "nr_style": [0, 1],
        "nr_passes": [0, 2], "fg": [True, False], "feeder": ["stable", "pre", "v0.14.0", "v2.2.0-beta.1"],
        "opti_build": ["", "wilsjo2"], "dxvk": [True, False], "mfg": [True], "vr": [True], "remix_swap": [True],
        "gpu_pref": [False], "feed_helper": [True, False], "opti_proxy": ["", "dxgi.dll", "winmm.dll"],
        "reshade_proxy": ["", "d3d11.dll"], "own_fg": ["", "sm86"], "overlay_key": ["Insert", "F10", "route default"],
        "target_fps": ["60", "abc", 1000, "", 90.7],
        "probe": [False, True], "nr_off": [True], "hud_untouched": [True], "vr_headset": [True],
        "fps_cap": [60, 0, 61, True], "highlight_protect": [True, False], "hp_strength": [30, -1, 101, 7.5],
        "hp_threshold": [90, 20], "look_tone": [0, 55], "look_skin": [100, -5], "look_mask": [1, 0, 2, True],
        "fov_scale": [75, 10, 9, 101, -1, True, 62.5], "fov_preset": [0, 7, 8, -1, True],
        "fov_passes": [1, 3, 0, 4, True], "fov_foveated": [False, True, 0],
    }


def requests(base: Path, games: list[Path]):
    gs = fixtures(base)
    a_bin = str(base / "a" / "bin")
    # ---- pure functions
    for t in ["", "One. Two", "a; b. c", "x" * 200, "no stop here at all " * 10, ". leading", " spaced  out\ttext. y",
              "\u00e9t\u00e9. ok"]:
        for lim in (130, 5, 90):
            yield {"op": "fns", "text": t, "limit": lim, "entry": None, "dir": a_bin}
    for t in ["2024-02-29 10:11:12", "2023-02-29 10:11:12", "2024-1-5 3:4:5", "2024-01-05 10:11:61", "2024-01-05T10:11:12",
              "2024-01-05 10:11:12.123", "0000-01-01 00:00:00", "garbage", "2024-13-01 00:00:00", "1999-12-31 23:59:59z",
              "2024-01-05  10:11:12", "DX9", "DX12"]:
        yield {"op": "fns", "text": t, "limit": 130, "entry": None, "dir": str(base / "b")}
    for e in [None, {}, {"routes": {"feeder": {"worked": 2, "failed": 1}, "native": {"worked": 0, "failed": 0},
                                    "opti": {"worked": "3"}, "x": 5}},
              {"routes": {"a": {"worked": 1}, "b": {"worked": 1, "failed": 4}, "c": {"worked": 2.9}}},
              {"routes": {"a": {"worked": "1.5"}}}, {"routes": [1]}, [1, 2]]:
        yield {"op": "fns", "text": "", "limit": 130, "entry": e, "dir": str(base / "c")}

    # ---- every route on every game shape, with the settings that route shows
    vals = _settings_values()
    for gi in range(len(gs)):
        for r in ROUTES:
            steps = [["enter", gi], ["route", r]]
            for k in ("workres", "feeder", "keep_dlss", "dlssd", "dxvk", "opti_build", "nr_passes", "own_fg"):
                steps.append(["set", k, vals[k][-1] if k != "feeder" else "v0.14.0"])
            steps += [["reset"]]
            yield S(gs, steps)
    # ---- every setting value, on four routes
    for r in ("feeder", "optiscaler", "native", "standalone", "foveated"):
        for k, vs in vals.items():
            steps = [["enter", 0], ["route", r]] + [["set", k, x] for x in vs]
            yield S(gs, steps, core=world(**{"prefs.find_renodx": A(["C:\\Users\\x\\Downloads\\renodx-dlss5.addon64", []]),
                                             "ownfg.available": A(["sm86", "bogus"]), "gpupref.hybrid": A(True),
                                             "gpu.hdr_on": A(True), "optiscaler.is_optiscaler": A(False),
                                             "reshade_ini.overlay_key_name": A("F10")}))
    # opti_proxy over a file that is the game's own, and the dlss beside it
    yield S(gs, [["enter", 0], ["route", "optiscaler"], ["set", "opti_proxy", "nvngx_dlss.dll"],
                 ["set", "keep_dlss", False], ["set", "route", "feeder"]])

    # ---- entering
    sup_up = dict(SUPPORT, native_dlss=False, upscaler="fsr", upscaler_evidence=["ffx_fsr2.dll", "b", "c"],
                  shared_from="people", recommended="optiscaler")
    sup_none = dict(SUPPORT, native_dlss=False, evidence=[], recommended="native", options=["native", "feeder"])
    for over, gi in [
        ({}, 0), ({"dlss.detect": A(sup_up)}, 1), ({"dlss.detect": A(sup_none)}, 1), ({"dlss.detect": A(sup_none)}, 0),
        ({"dlss.detect": R("OSError", "cannot read the folder")}, 0),
        ({"gpu.detect": A([None, None]), "gpu.other_vendor": A("AMD")}, 0),
        ({"gpu.detect": R("OSError", "no wmi"), "gpu.other_vendor": R("OSError", "x")}, 1),
        ({"gpu.no_dlss_here": A("GTX 16 cards have no tensor cores")}, 0),
        ({"gpu.no_dlss_here": R("RuntimeError", "x")}, 0),
        ({"installer.check_supported": A([False, "protected"])}, 3),
        ({"installer.wants_dxvk": A(True)}, 2),
        ({"anticheat.detect": A({"present": True, "summary": "EasyAntiCheat", "found": "EasyAntiCheat_x64.dll"}),
          "reengine.detected": A(True), "games._recorded_exe": A("Other.exe"),
          "installer.other_ngx_hooks": A(["OptiScaler.dll", "nvngx.dll", "dlssg_to_fsr3.dll", "four.dll"])}, 0),
        ({"installer._previous_manifest": A({"path": "optiscaler", "components": {"remix_runtime": True},
                                             "files": ["a.dll"], "exe": "game.exe", "notes": []}),
          "installer.options_from_manifest": A({"path": "optiscaler", "nr": {"WorkingScale": 0.6, "Preset": 2, "Style": 1,
                                                                            "Passes": 3},
                                                "opti_build": "wilsjo2", "opti_proxy": "winmm.dll", "fg": True,
                                                "own_fg": "sm86", "reshade_proxy": "dxgi.dll", "dlssnr": "310.5"}),
          "ownfg.forgotten": A(False)}, 1),
        ({"installer._previous_manifest": A({"path": "feeder"}),
          "installer.options_from_manifest": A({"path": "feeder", "feed": {"work_resolution": 70.4, "preset": 2,
                                                                          "hdr": 1}, "feeder_tag": "v0.14.0",
                                                "dxvk": True, "keep_game_dlss": False, "dlss": "310.4",
                                                "renodx": "4.55", "reshade_proxy": "d3d11.dll", "dlssd": "310.3 rr",
                                                "provider": 2, "vr": True})}, 0),
        ({"installer._previous_manifest": A({"path": "bogus"}),
          "installer.options_from_manifest": A({"path": "bogus"})}, 0),
        ({"installer._previous_manifest": A({"path": "x", "notes": [net.ROLLED_BACK_NOTE, net.STOP_NOTE + "timed out"]})}, 2),
        ({"installer._previous_manifest": A({"notes": [net.ROLLED_BACK_NOTE]})}, 2),
        ({"installer._previous_manifest": A([1, 2])}, 2),
        ({"installer._previous_manifest": R("OSError", "denied")}, 2),
        ({"mfg.applies": A([True, "x"]), "prefs.find_renodx": R("OSError", "x"), "ownfg.available": R("OSError", "x")}, 1),
        ({"sources.rhi_catalog": R("OSError", "offline"), "sources.feeder_releases": R("RuntimeError", "rate")}, 0),
        ({"sources.last_fallback": A("used the cached list")}, 0),
        ({"installer.reliability": R("ValueError", "x")}, 0),
        ({"installer.plan": R("ValueError", "x"), "reshade_ini.overlay_key_name": A("F10"),
          "dlss.detect": A(dict(SUPPORT, recommended="standalone"))}, 0),
        ({"dlss.detect": A(dict(SUPPORT, recommended="nosuch", options=["nosuch", "feeder"]))}, 0),
        ({"community.advice": A(["2 of 3 worked on feeder"]), "community.driver_note": A("driver 616 faults"),
          "community.measured_note": A("costs 3 ms"),
          "community.for_game": A({"routes": {"feeder": {"worked": 2, "failed": 1}}})}, 0),
        ({"community.class_line": A("DX11 games: 5 of 9"), "gpu.hdr_on": A(True)}, 0),
        ({"community.fetch": R("OSError", "offline")}, 0),
        ({"dlss.detect": A(dict(SUPPORT, options=["remix", "feeder"], recommended="remix"))}, 2),
    ]:
        yield S(gs, [["enter", gi], ["enter", gi], ["enter", (gi + 1) % len(gs)]], core=world(**over))
    # profile chosen before the game is entered carries its route
    yield S(gs, [["load_profile", "mine"], ["enter", 1]],
            core=world(**{"profiles.load": A({"path": "optiscaler", "nr": {"Preset": 1}}),
                          "profiles.describe": A(["optiscaler", "preset 1"])}))
    # an emulator, the video player and a protected exe
    for gi in (3, 4, 5):
        yield S(gs, [["enter", gi], ["api", ""], ["api", "DX11"], ["bits", 32], ["bits", 64]],
                core=world(**{"pe.detect_api": A(["DX12", "imports d3d12.dll"])}))
    yield S(gs, [["enter", 5], ["api", ""]], core=world(**{"pe.detect_api": R("OSError", "x")}))
    yield S(gs, [["enter", 0], ["exe", gs[0]["candidates"][1]], ["exe", gs[0]["candidates"][1]],
                 ["exe", str(base / "a" / "new.exe")]],
            core=world(**{"games.enrich": A({"api": "DX12", "bitness": 64, "api_why": "imports"}),
                          "installer.check_supported": [{"ret": [True, ""]}, {"ret": [True, ""]},
                                                        {"ret": [False, "no exe"]}, {"ret": [True, ""]}]}))
    yield S(gs, [["exe", "x.exe"], ["api", "DX9"], ["bits", 32], ["reset"], ["install"], ["uninstall"], ["start"],
                 ["preview"], ["versions"], ["compare"], ["folder"], ["diagnose"], ["apply_tune"], ["share"],
                 ["use_seen"], ["forget_own_fg"], ["set", "route", "feeder"], ["set", "workres", 80]])

    # ---- install
    rep_ok = {"written": ["a", "b", "c"], "notes": ["kept your ReShade.ini"], "warnings": ["w1"],
              "skipped": ["d3dcompiler_47.dll"]}
    rep_lost = dict(rep_ok, warnings=[installer.RECORD_LOST_HEAD + "the disk is full"])
    ev = [["step", 0, 3, "reshade"], ["prog", 10, "dl 1/3"], ["prog", 20, "dl 2/3"], ["log", "unpacked"],
          ["step", 1, 3, "add-on"], ["step", 2, 3, "done"]]
    for over, view, gi in [
        ({"installer.install": [{"ret": rep_ok, "events": ev}]}, {}, 0),
        ({"installer.install": [{"ret": rep_ok, "events": ev}]}, {"paint_progress": True, "watch_on": True}, 0),
        ({"installer.install": [{"ret": rep_lost}]}, {}, 1),
        ({"installer.install": A(rep_ok)}, {}, 4),
        ({"installer.install": R("InstallError", "That file was not written: dxgi.dll is locked.\nClose the game.")}, {}, 0),
        ({"installer.install": R("OSError", "[Errno 28] No space left on device"), "net.is_disk_full": A(True),
          "net.disk_full_message": A("The disk is full: free 2 GB.")}, {}, 0),
        ({"installer.install": R("PermissionError", "denied"), "net.is_disk_full": A(False),
          "installer._previous_manifest": A({"notes": [net.ROLLED_BACK_NOTE, net.STOP_NOTE + "denied"]})}, {}, 0),
        ({"installer.install": R("OSError", "x"), "net.is_disk_full": R("TypeError", "x")}, {}, 0),
        # ctl-disk-full: the message raising too
        ({"installer.install": R("OSError", "[Errno 28] No space left on device"), "net.is_disk_full": A(True),
          "net.disk_full_message": R("OSError", "x")}, {}, 0),
        ({"installer.install": R("InstallError", "   ")}, {}, 0),
        ({"anticheat.detect": A({"present": True, "summary": "BattlEye", "found": "BEService.exe"})}, {"ask": [False]}, 0),
        ({"anticheat.detect": A({"present": True, "summary": "BattlEye", "found": "BEService.exe"})}, {"ask": [True]}, 0),
        ({"anticheat.detect": [{"ret": {"present": False}}, {"raise": ["OSError", "x"]}]}, {}, 0),
        ({"installer.check_supported": [{"ret": [True, ""]}, {"ret": [False, "no"]}]}, {}, 0),
        ({"installer.check_supported": [{"ret": [True, ""]}, {"raise": ["ValueError", "x"]}]}, {}, 0),
    ]:
        yield S(gs, [["enter", gi], ["install"], ["install"]], core=world(**over), view=view)
    yield S(gs, [["enter", 0], ["busy", True], ["install"], ["autopilot"], ["uninstall"], ["preview"], ["diagnose"],
                 ["start"], ["versions"], ["forget_own_fg"]])
    # the page moved on before the job answered
    for job, over in [("install", {"installer.install": A(rep_ok)}),
                      ("install", {"installer.install": R("InstallError", "nope")}),
                      ("uninstall", {}), ("autopilot", {}),
                      ("diagnose", {"diagnose.analyse": A({"ran": True, "verdict": "Working.", "findings": []})}),
                      ("start", {}), ("preview", {"installer.preview": A({"x": 1}), "installer.preview_lines": A(["a"])})]:
        yield S(gs, [["enter", 0], ["hold", True], [job], ["hold", False], ["enter", 1], ["release"]],
                core=world(**over), view={"ask": [True, True]})

    # ---- autopilot
    out_ok = {"attempts": [{"route": "native", "ours": [], "note": "started it"},
                           {"route": "feeder", "ours": ["dxgi.dll"], "elsewhere": []}], "ok": True, "installed": "feeder"}
    out_left = {"attempts": [{"route": "feeder", "ours": ["a"], "elsewhere": ["b"]}], "ok": False, "left": "zzz"}
    aev = [["options", "native"], ["log", "installing native", "head"], ["stop"], ["install", "feeder"],
           ["options", "nosuch"]]
    for over, view, steps in [
        ({"autopilot.run": [{"ret": out_ok, "events": aev}],
          "installer.install": [{"ret": rep_ok, "events": [["log", "inside"]]}]}, {"ask": [True]}, [["autopilot"]]),
        ({}, {"ask": [False]}, [["autopilot"]]),
        ({"autopilot.may_start": A([False, "it is a Store game"])}, {"ask": [True]}, [["autopilot"]]),
        ({"autopilot.run": A(out_left)}, {}, [["autopilot", ["native", "nosuch"], False]]),
        ({"autopilot.run": A(out_ok)}, {}, [["autopilot", ["nosuch"], False]]),
        ({"autopilot.plan": A([])}, {}, [["autopilot"]]),
        ({"autopilot.run": R("InstallError", "refused")}, {}, [["autopilot"]]),
        ({"autopilot.run": R("ValueError", "bad")}, {}, [["autopilot"]]),
        ({"autopilot.plan_reasons": R("OSError", "x")}, {}, [["autopilot"]]),
        ({"autopilot.run": [{"ret": out_ok, "events": [["install", "feeder"]]}],
          "installer.install": R("InstallError", "inner")}, {}, [["autopilot"]]),
        ({"autopilot.summary": R("RuntimeError", "x")}, {}, [["autopilot"]]),
        ({}, {}, [["hold", True], ["autopilot"], ["stop"], ["hold", False], ["release"]]),
        ({"autopilot.run": A(dict(out_ok, installed="feeder"))}, {}, [["route", "native"], ["autopilot", None, False]]),
    ]:
        for gi in (0, 4):
            gdir = gs[gi]["folder"] + ("\\bin" if gi == 0 else "")
            yield S(gs, [["enter", gi]] + steps, core=world(**over), view=view,
                    init={"sm": 89, "plans": {gdir: {"routes": ["uplift", 5, "native"]}, "other": {"routes": "x"}}})

    # ---- uninstall
    for over, view in [
        ({}, {"ask": [True]}), ({}, {"ask": [False]}),
        ({"installer.uninstall": R("RateLimited", "GitHub is rate limiting")}, {}),
        ({"installer.uninstall": R("OSError", "locked")}, {}),
        ({"installer.uninstall": [{"ret": ["a"], "events": [["log", "removed a"]]}],
          "prefs.vulkan_games_or_none": A([]), "vulkan.machine_leftover": A(["HKLM layer"]),
          "installer.machine_leftover_text": A("ReShade's layer is still registered")}, {}),
        ({"prefs.vulkan_games_or_none": A([]), "vulkan.machine_leftover": R("OSError", "x")}, {}),
        ({"prefs.vulkan_games_or_none": A([]), "vulkan.machine_leftover": A(["x"]),
          "installer.machine_leftover_text": R("ValueError", "x")}, {}),
    ]:
        yield S(gs, [["enter", 0], ["uninstall"]], core=world(**over), view=view,
                init={"sm": 89, "verdicts": {a_bin: {"ok": True}, "z": {}}, "plans": {a_bin: {}, "y": {}}})
    yield S(gs, [["enter", 0], ["hold", True], ["uninstall"], ["hold", False], ["enter", 1], ["release"]],
            core=world(**{"prefs.vulkan_games_or_none": A([]), "vulkan.machine_leftover": A(["x"]),
                          "installer.machine_leftover_text": A("left")}))

    # ---- start, preview, versions, compare, folder
    for over, view in [({}, {}), ({}, {"watch_on": True}), ({"autopilot.start": A([False, ""])}, {}),
                       ({"autopilot.start": A([False, "Steam is not running"])}, {}),
                       ({"autopilot.start": R("OSError", "no such file")}, {}), ({"autopilot.start": A([True, None])}, {})]:
        for gi in (0, 1):
            yield S(gs, [["enter", gi], ["start"]], core=world(**over), view=view)
    for over in [{"installer.preview": A({"files": 2}),
                  "installer.preview_lines": A(["cannot write x", "warning: y", "outside z", "plain"])},
                 {"installer.preview": R("ValueError", "bad options")},
                 {"installer.preview": A(None), "installer.preview_lines": R("TypeError", "x")}]:
        yield S(gs, [["enter", 0], ["preview"]], core=world(**over))
    items_v = [{"name": "ReShade", "installed": "6.3", "latest": "6.4", "outdated": True, "note": ""},
               {"name": "add-on", "installed": "4.6", "latest": "4.6", "outdated": False, "note": ""},
               {"name": "feeder", "installed": "v2", "latest": "v3", "outdated": False, "note": ""},
               {"name": "x", "installed": "1", "latest": "1", "outdated": False, "note": "pinned"}]
    for over in [{"components.check": A(items_v), "components.summary": A("1 of 4 is outdated")},
                 {"components.check": A(items_v[1:2]), "components.summary": A("all current")},
                 {"components.check": A([])}, {"components.check": R("OSError", "x")}]:
        for gi in (0, 2):
            yield S(gs, [["enter", gi], ["versions"]], core=world(**over))
    yield S(gs, [["enter", 0], ["compare"], ["folder"]], view={"open_compare": "no screenshots"})
    yield S(gs, [["enter", 1], ["compare"], ["folder"]])

    # ---- own files
    for over, view in [
        ({}, {"pick_file": [""]}),
        ({"prefs.is_renodx_sf": A(True)}, {"pick_file": ["C:/Users/x/Downloads/renodx-dlss.addon64"]}),
        ({"prefs.is_renodx_sf": A(False)}, {"pick_file": ["C:\\Users\\x\\Downloads\\renodx-dlss5.addon64"]}),
        ({"prefs.is_renodx_sf": R("OSError", "x")}, {"pick_file": ["C:\\x.addon64"]}),
        ({"prefs.remember_renodx": R("OSError", "x")}, {"pick_file": ["C:\\x.addon64"]}),
    ]:
        yield S(gs, [["enter", 0], ["route", "renodx"], ["pick_renodx"], ["route", "feeder"]], core=world(**over), view=view)
        yield S(gs, [["pick_renodx"]], core=world(**over), view=view)
    for over, view, sm in [
        ({}, {"pick_files": [[]]}, 89),
        ({"ownfg.identify": A(["sm86", ["C:\\d\\version.dll", "C:\\d\\dlssg_sm86.ini"]])},
         {"pick_files": [["C:/d/version.dll", "C:/d/dlssg_sm86.ini"]]}, 89),
        ({"ownfg.identify": A(["sm86", []])}, {"pick_files": [["C:/d/version.dll"]]}, 86),
        ({"ownfg.identify": A(["enabler", []])}, {"pick_files": [["C:/d/version.dll"]]}, None),
        ({"ownfg.identify": R("OwnFgError", "these are not frame generation files")}, {"pick_files": [["C:/a.dll"]]}, 89),
        ({"ownfg.identify": A(["sm86", []]), "ownfg.store": R("PermissionError", "denied")}, {"pick_files": [["C:/a.dll"]]}, 89),
        ({"ownfg.identify": R("ValueError", "x")}, {"pick_files": [["C:/a.dll"]]}, 89),
    ]:
        yield S(gs, [["enter", 1], ["route", "optiscaler"], ["pick_own_fg"]], core=world(**over), view=view,
                init={"sm": sm})
    for over, view in [
        ({"ownfg.identify": A(["sm86", []])}, {"pick_files": [["C:/a.dll"]], "ask": [False]}),
        ({"ownfg.identify": A(["sm86", []]),
          "installer._previous_manifest": A({"own_fg": {"recipe": "sm86", "files": ["version.dll"]}})},
         {"pick_files": [["C:/a.dll"]], "ask": [True]}),
        ({"ownfg.identify": A(["sm86", []]), "installer._previous_manifest": R("OSError", "x")},
         {"pick_files": [["C:/a.dll"]], "ask": [True]}),
    ]:
        yield S(gs, [["enter", 1], ["route", "optiscaler"], ["pick_own_fg"], ["forget_own_fg"], ["forget_own_fg"]],
                core=world(**over), view=view)

    # ---- profiles
    popt = {"path": "optiscaler", "nr": {"WorkingScale": "0.5", "Preset": 9, "Style": "2", "Passes": 2.4},
            "feed": [1], "opti_build": "nosuch", "opti_proxy": "nosuch.dll", "own_fg": "sm86"}
    for over, view, steps in [
        ({"profiles.load": A(popt), "profiles.describe": A(["a", "b"]), "ownfg.forgotten": A(True)}, {},
         [["load_profile", "mine"], ["load_profile", "(none)"]]),
        ({"profiles.load": R("ValueError", "not a profile")}, {}, [["load_profile", "mine"]]),
        ({"profiles.load": A({"path": "feeder", "feed": {"work_resolution": "x", "preset": 1, "depth": 1}}),
          "profiles.is_builtin": A(True), "profiles.describe": A(["quality"])}, {}, [["load_profile", "quality"]]),
        ({"profiles.load": A({"path": "nosuch"}), "profiles.describe": A([])}, {}, [["load_profile", "mine"]]),
        ({"profiles.load": A({"path": "feeder", "feed": {"depth": 1, "preset": 2}}), "profiles.describe": A([])}, {},
         [["load_profile", "mine"], ["install"]]),
        ({"profiles.save": A("C:\\p\\mine.json")}, {"ask_text": ["  mine  "]}, [["save_profile"]]),
        ({}, {"ask_text": [None]}, [["save_profile"]]),
        ({}, {"ask_text": [""]}, [["save_profile"]]),
        ({"profiles.save": R("OSError", "read-only")}, {"ask_text": ["x"]}, [["save_profile"]]),
        ({}, {}, [["delete_profile"]]),
        ({"profiles.load": A({"path": "feeder"}), "profiles.describe": A([]),
          "profiles.is_builtin": [{"ret": False}, {"ret": True}]}, {}, [["load_profile", "quality"], ["delete_profile"]]),
        ({"profiles.load": A({"path": "feeder"}), "profiles.describe": A([])}, {"ask": [False, True]},
         [["load_profile", "mine"], ["delete_profile"], ["delete_profile"]]),
        ({"profiles.list_profiles": R("UnicodeDecodeError", "x")}, {}, []),
    ]:
        for r in ("feeder", "optiscaler"):
            yield S(gs, [["enter", 0], ["route", r]] + steps, core=world(**over), view=view)

    # ---- diagnosis, Windows' fault record, tuning, sharing
    f_ok = {"level": "ok", "title": "ReShade loaded", "detail": ""}
    f_bad = {"level": "bad", "title": "the add-on never ran", "detail": "no lines"}
    f_warn = {"level": "warn", "title": "slow", "detail": "12 ms"}
    f_info = {"level": "info", "title": "If you DID start it, x", "detail": ""}
    f_play = {"level": "info", "title": "then play once and check again", "detail": ""}
    rep_w = {"ran": True, "verdict": "Working. It ran at 60 fps.", "route": "feeder", "findings": [f_ok, f_warn],
             "log_time": "10:01", "never_ran": False}
    rep_n = {"ran": False, "verdict": "It never ran.", "route": "optiscaler", "findings": [f_info, f_bad],
             "log_time": "", "never_ran": True}
    rep_p = {"ran": True, "verdict": "ReShade loaded - play once and check again.", "route": "feeder",
             "findings": [f_play, f_warn, f_bad, f_warn], "log_time": "", "never_ran": False}
    rep_f = {"ran": True, "verdict": "It failed.", "route": "remix", "findings": [f_bad, {"level": "odd", "title": "x"}],
             "log_time": "", "never_ran": False}
    meas = {"fps": 59.6, "route": "feeder", "resolution": 80, "ms": 3.1}
    sug = {"lines": ["drop to 70%"], "resolution": 70}
    crash_now = {"when": "2023-11-14 22:14:00", "module": "C:\\Games\\x\\nvngx.dll", "exe": "game.exe"}
    crash_old = {"when": "2001-01-01 00:00:00", "module": "ntdll.dll", "exe": "game.exe"}
    base_d = {"installer._previous_manifest": A({"path": "feeder"}), "diagnose._tail": A("tail"),
              "diagnose._last_feed_session": A("feed"), "diagnose._last_run": A("run"),
              "autotune.ran_at_exact": A(None), "autotune.measure": A(meas), "autotune.history": A([[80, 3.1]]),
              "autotune.cost_lines": A(["80% costs 3 ms"]), "autotune.suggest": A(sug), "autotune.shared": A({"res": 80}),
              "wincrash.last_crash": A(None), "wincrash.describe": A(None)}
    cases = [
        {"diagnose.analyse": A(rep_w)},
        {"diagnose.analyse": A(rep_w), "prefs.get": [{"ret": 60}, {"ret": ""}]},
        {"diagnose.analyse": A(rep_w), "prefs.get": [{"ret": 60}, {"ret": ""}], "autotune.suggest": A(None)},
        {"diagnose.analyse": A(rep_w), "prefs.get": [{"ret": "1e999"}, {"ret": ""}]},
        {"diagnose.analyse": A(rep_w), "autotune.cost_lines": R("ValueError", "x")},
        {"diagnose.analyse": A(rep_w), "autotune.ran_at_exact": A(75), "autotune.written_after": A(True)},
        {"diagnose.analyse": A(rep_w), "autotune.ran_at_exact": A(75), "autotune.written_after": A(False),
         "diagnose._opti_log": A("C:\\g\\OptiScaler.log")},
        {"diagnose.analyse": A(rep_w), "autotune.measure": R("ValueError", "x")},
        {"diagnose.analyse": A(rep_n), "community.next_route": A("try native next"), "community.driver_note": A("driver note")},
        {"diagnose.analyse": A(rep_f)},
        {"diagnose.analyse": R("OSError", "log locked")},
        {"installer.last_failure": R("ValueError", "x")},
        {"diagnose.analyse": A(rep_w), "wincrash.last_crash": A(crash_now),
         "wincrash.describe": A(["Windows recorded a crash", "in nvngx.dll"]), "diagnose._installed_at": A(5.5),
         "diagnose._manifest": A({"proxy": "dxgi.dll", "files": ["dxgi.dll", 5], "path": "feeder"})},
        {"diagnose.analyse": A(rep_n), "wincrash.last_crash": A(crash_now), "wincrash.describe": A(["Windows recorded a crash", "detail"])},
        {"diagnose.analyse": A(dict(rep_n, route="remix")), "wincrash.last_crash": A(dict(crash_now, module="")),
         "wincrash.describe": A(["c", "d"])},
        {"diagnose.analyse": A(rep_n), "wincrash.last_crash": A(dict(crash_now, module="D:\\other\\x.dll")),
         "wincrash.describe": A(["c", "d"])},
        {"diagnose.analyse": A(rep_p), "wincrash.last_crash": A(crash_now), "wincrash.describe": A(["c", "d"])},
        {"diagnose.analyse": A(dict(rep_w, route="optiscaler")), "wincrash.last_crash": A(crash_old),
         "wincrash.describe": A(["c", "d"])},
        {"diagnose.analyse": A(rep_w), "wincrash.last_crash": A(crash_now), "wincrash.describe": A(["c", "d"]),
         "diagnose._manifest": A({"path": "optiscaler"}), "diagnose._opti_log": A(None)},
        {"diagnose.analyse": A(rep_w), "wincrash.last_crash": A(crash_now), "wincrash.describe": A(["c", "d"]),
         "diagnose._manifest": A({"path": "standalone"}), "diagnose.chain._other_standalone": A(True)},
        {"diagnose.analyse": A(rep_w), "wincrash.last_crash": R("OSError", "x")},
        {"diagnose.analyse": A(rep_w), "diagnose._manifest": R("OSError", "x"), "wincrash.last_crash": A(crash_now),
         "wincrash.describe": A(["c", "d"])},
        {"diagnose.analyse": A(rep_w), "watch.last_sighting": A({"exe": "C:\\elsewhere\\other.exe"}),
         "installer._previous_manifest": A({"exe": "game.exe"})},
    ]
    for over in cases:
        for gi in (0, 1):
            w = world(**base_d)
            w.update(over)
            steps = [["enter", gi], ["diagnose"], ["share"], ["apply_tune"], ["route", "optiscaler"], ["diagnose"],
                     ["apply_tune"], ["share"]]
            yield S(gs, steps, core=w, view={"ask": [True, True, False, True]})
    # sharing: every answer path
    for over, view in [
        ({"community.record": A({"route": "feeder", "res": 80, "ms": 3.1, "fps": 60, "up": "dlss"}),
          "community.issue_url": A("https://example.invalid/issue")}, {"ask": [True]}),
        ({"community.record": A({"res": 80}), "community.issue_url": R("ValueError", "too long")}, {"ask": [True]}),
        ({"community.record": A({"route": "optiscaler", "res": 75, "ms": 2.0}), "community.issue_url": A("u")},
         {"ask": [True], "open_url": "no browser"}),
        ({"community.record": A({}), "gpu.detect": R("OSError", "x")}, {"ask": [False, True]}),
        ({"community.record": R("ValueError", "x")}, {"ask": [True]}),
    ]:
        for verdict in ("Working. Fine.", "Working - confirm in the tab.", "It failed."):
            w = world(**base_d)
            w.update(over)
            w["diagnose.analyse"] = A(dict(rep_w, verdict=verdict))
            yield S(gs, [["enter", 0], ["diagnose"], ["share"]], core=w, view=view)
    # the foveated route shares as "foveated"; an unseen verdict is the
    # person's answer, never filed as failed on its own
    for verdict, view in (("Working - confirm in the tab.", {"ask": [True, True]}),
                          ("Working - confirm in the tab.", {"ask": [False, True]}),
                          ("Working - confirm in the tab.", {"ask": [False, False]}), ("Working. Fine.", {"ask": [True]})):
        w = world(**base_d)
        w["dlss.detect"] = A(dict(SUPPORT, options=["feeder", "foveated"]))
        w["community.record"] = A({"route": "foveated"})
        w["diagnose.analyse"] = A(dict(rep_w, verdict=verdict, route="foveated"))
        w["diagnose._manifest"] = A({"path": "foveated", "fov": {"NrPasses": 2}})
        yield S(gs, [["enter", 0], ["route", "foveated"], ["diagnose"], ["share"]], core=w, view=view)
    # 3.0: the shared result's settings, "apply what worked", untried routes,
    # autotune's shared point, the clip, the amd route
    for over, view in [
        ({"community.record": A({"route": "feeder", "res": 80, "set": {"wa": 75, "pr": 2, "fg": True, "nr": "310.5"}}),
          "community.settings_of": A({"wa": 75, "pr": 2})}, {"ask": [True]}),
        ({"community.record": A({"set": {"ob": "wilsjo2", "pa": 1, "fg": False}, "up": "fsr"}),
          "community.settings_of": A({})}, {"ask": [True]}),
        ({"community.record": A({"set": {}}), "community.settings_of": R("ValueError", "bad record")}, {"ask": [True]}),
        ({"community.record": A({"set": ["wa"]})}, {"ask": [False]}),
    ]:
        for verdict in ("Working. Fine.", "Working - confirm in the tab."):
            w = world(**base_d)
            w.update(over)
            w["diagnose.analyse"] = A(dict(rep_w, verdict=verdict))
            w["diagnose._manifest"] = A({"path": "feeder", "feed_cfg": {"work_resolution": 75}})
            yield S(gs, [["enter", 0], ["diagnose"], ["share"]], core=w, view=view)
    for over in [{"community.cached": R("OSError", "x")},
                 {"community.cached": A({"games": {"game.exe": {"routes": {}}}}),
                  "community.for_game": A({"measured": {"feeder": {"res": 60, "fps": 80, "n": 3}}})}]:
        w = world(**base_d)
        w.update(over)
        w["diagnose.analyse"] = A(rep_w)
        w["prefs.get"] = [{"ret": 60}, {"ret": ""}]
        yield S(gs, [["enter", 0], ["diagnose"], ["apply_tune"]], core=w)
    worked_cases = [
        (A([{"wa": 75, "pr": 1}, 3, 4]), A({"workres": 75, "preset": 1})),
        (A([{"st": 1, "pr": 2, "wa": 60, "ob": "wilsjo2", "nr": "310.5", "fg": True, "pa": 2}, 5, 6]),
         A({"nr_style": 1, "nr_preset": 2, "workres": 60, "opti_build": "wilsjo2", "dlssnr": "310.5", "fg": True,
            "nr_passes": 2})),
        (A([{"pr": 99}, 3, 3]), A({"preset": 99, "workres": True, "dlssnr": "9.9", "provider": "3", "nr_style": 1.0})),
        (A([{"wa": 100}, 3, 3]), A({"workres": 100, "provider": 3})),
        (A([{}, 0, 0]), A({"workres": 50})),
        (A(None), A({})),
        (R("ValueError", "x"), A({})),
        (A([{"wa": 50}, 3, 4]), R("KeyError", "wa")),
        (A([{"wa": 50}, 3, 4]), A(["x"])),
    ]
    untried = [A("Nobody has shared a result for the feeder in this game yet."), A(""), R("ValueError", "x")]
    for i, (ws, ps) in enumerate(worked_cases):
        for r in ("feeder", "optiscaler"):
            for gi in (0, 1):
                w = world(**{"community.worked_settings": ws, "community.page_settings": ps,
                             "community.untried_note": untried[i % 3]})
                steps = [["enter", gi], ["route", r], ["worked"], ["worked"]]
                if i % 2:
                    steps = [["enter", gi], ["route", r], ["busy", True], ["worked"], ["busy", False],
                             ["route", "native"], ["worked"], ["route", r], ["worked"]]
                yield S(gs, steps, core=w)
    # the clip: offered only while the watcher sees the installed game running
    for ans, view in [
        ([{"ret": "C:\\Videos\\Alpha 2023.mp4", "events": [["log", "capture: Desktop Duplication, NVENC"]]}],
         {"running": True}),
        (R("Exception", "ReShade's effect toggle key is not bound"), {"running": True}),
        (R("ValueError", ""), {"running": True}),
        (A(None), {"running": True}),
        (A("C:\\v\\x.mp4"), {"running": False}),
    ]:
        for gi in (0, 2):
            w = world(**{"clip.record": ans})
            yield S(gs, [["enter", gi], ["clip"], ["hold", True], ["clip"], ["clip"], ["release"], ["clip"]],
                    core=w, view=view)
    # the amd route on a Radeon
    amd_sup = dict(SUPPORT, recommended="amd", options=["amd"], native_dlss=False, upscaler="fsr")
    for card, refusal, sup in [
        (A(["AMD Radeon RX 9070 XT", "rdna4"]), A(None), amd_sup),
        (A(["AMD Radeon RX 6800", "old"]), A("AMD Radeon RX 6800 is older than RDNA3 (RX 7000)."), amd_sup),
        (A(None), A(None), dict(amd_sup, native_dlss=True, upscaler="")),
        (R("OSError", "x"), A(None), dict(amd_sup, upscaler="")),
    ]:
        for gi in (0, 1, 2, 3):
            for comps in ({"dlssnr-amd": "0.1.1m1"}, {"dlssnr-amd": ""}, {}):
                w = world(**{"gpu.detect": A([None, None]), "gpu.other_vendor": A("AMD"), "gpu.amd_card": card,
                             "gpu.amd_refusal": refusal, "dlss.detect": A(sup),
                             "installer.install": A({"written": ["dxgi.dll"], "notes": ["dlssnr-amd version: x"],
                                                     "warnings": [], "skipped": [], "components": comps})})
                yield S(gs, [["enter", gi], ["route", "amd"], ["install"]], core=w, init={"sm": None})
    w = world(**{"gpu.detect": A([None, None]), "gpu.other_vendor": A("Intel")})
    yield S(gs, [["enter", 0]], core=w, init={"sm": None})

    # apply_tune writes
    for over in [{}, {"feedcfg.write": R("PermissionError", "read-only")},
                 {"optiscaler.enable_nr": [{"ret": None, "events": [["log", "  OptiScaler.ini: WorkingScale=0.7"]]}]},
                 {"optiscaler.enable_nr": R("OSError", "locked")}]:
        for r in ("feeder", "optiscaler"):
            w = world(**base_d)
            w.update(over)
            w["diagnose.analyse"] = A(rep_w)
            w["prefs.get"] = [{"ret": 60}, {"ret": ""}]
            w["autotune.measure"] = A(dict(meas, route=r))
            yield S(gs, [["enter", 0], ["route", r], ["diagnose"], ["apply_tune"], ["apply_tune"]], core=w)
    # after an answer: 'let autopilot try the rest' and 'try work area 50%'
    verdicts_after = ("It started, then the game crashed - see below", "Not started since the install - run it",
                      "Inconclusive - the feed did not get far enough to tell", "Working. Fine.",
                      "The game closed itself and nothing here recorded why", "It failed.")
    for verdict in verdicts_after:
        for r in ("feeder", "optiscaler", "native"):
            for gi, plans in ((0, None), (1, {}), (0, "tried")):
                w = world(**base_d)
                w["diagnose.analyse"] = A(dict(rep_w, verdict=verdict, route=r))
                w["autopilot.plan"] = A([r, "optiscaler", "feeder", "native"])
                init = {"sm": 89}
                if plans == "tried":
                    init["plans"] = {gs[gi]["folder"]: {"routes": list(ROUTES), "tried": ["optiscaler", 5, "bridge"]},
                                     str(Path(gs[gi]["exe"]).parent): {"tried": ["feeder", "native"]}}
                elif plans is not None:
                    init["plans"] = plans
                steps = [["enter", gi], ["route", r], ["diagnose"], ["work_area"], ["rest"], ["work_area"],
                         ["set", "workres", 75], ["work_area"], ["rest"]]
                yield S(gs, steps, core=w, view={"ask": [False, True]}, init=init)
    for wr in (100, 50, 51, "80", None, True, 99.5):
        w = world(**base_d)
        w["diagnose.analyse"] = A(dict(rep_w, verdict="The game crashed with OptiScaler loaded"))
        yield S(gs, [["enter", 0], ["route", "optiscaler"], ["set", "workres", wr], ["diagnose"], ["work_area"],
                     ["busy", True], ["work_area"], ["rest"]], core=w)
    # an install that stopped, and an uninstall that stopped
    for gi in (0, 1, 2):
        for over in ({"installer.install": R("InstallError", "nope")},
                     {"installer.uninstall": R("OSError", "locked")},
                     {"installer.install": R("InstallError", "nope"), "installer.check_supported": A([False, "no"])}):
            w = world(**over)
            yield S(gs, [["enter", gi], ["install"], ["rest"], ["uninstall"], ["rest"]], core=w,
                    view={"ask": [True, True, False, True]})
    # the seen exe: the watcher saw another exe in the folder
    for seen in [gs[0]["candidates"][1], gs[0]["candidates"][0], str(base / "elsewhere.exe"), "",
                 gs[0]["candidates"][1].lower()]:
        for rec in ["game.exe", gs[0]["candidates"][0], ""]:
            w = world(**{"watch.last_sighting": A({"exe": seen}), "installer._previous_manifest": A({"exe": rec}),
                         "games.enrich": A({})})
            yield S(gs, [["enter", 0], ["use_seen"]], core=w)
    yield S(gs, [["enter", 0]], core=world(**{"watch.last_sighting": A([1]), "installer._previous_manifest": A({"exe": "x"})}))
    yield S(gs, [["enter", 0]], core=world(**{"watch.last_sighting": R("OSError", "x")}))

    # ---- the module functions over the fixture logs
    crashes = [crash_now, crash_old, {"when": "garbage", "module": "a/b.dll"}, {"when": "2024-01-01 00:00:00"},
               {"module": "x.dll", "exe": "e.exe"},
               {"when": "2023-11-14 22:14:00", "module": str(base / "a" / "bin" / "x.dll")},
               # ctl-fault-folder: a sibling folder that starts with the same name
               {"when": "2023-11-14 22:14:00", "module": str(base / "a" / "bin2" / "x.dll")},
               {"when": "2023-11-14 22:14:00", "module": str(base / "a2" / "x.dll")}]
    for gi in range(len(gs)):
        for cr in crashes:
            for man in [{}, {"path": "optiscaler"}, {"path": "standalone"}, {"path": "feeder"}, [1]]:
                for rp in [None, rep_w, rep_p]:
                    w = world(**{"diagnose._manifest": A(man), "diagnose._opti_log": A(None),
                                 "diagnose._installed_at": A(1.5),
                                 "installer._previous_manifest": A({"notes": [net.ROLLED_BACK_NOTE, net.STOP_NOTE + "x"]})})
                    yield S(gs, [["fns", gi, cr, rp]], core=w)


    # ---- the branches the plain scripts above do not reach
    t1, t40, tm200 = "2023-11-14 22:13:21", "2023-11-14 22:14:00", "2023-11-14 22:10:00"
    # what to press in the game: every route, both bitnesses, every provider and feeder tag
    for gi in (0, 2, 3, 4):
        for r in ROUTES:
            for extra in ([], [["set", "provider", 5]], [["set", "provider", 0], ["set", "feeder", "v0.14.0"]],
                          [["set", "feeder", "v2.1.0"], ["set", "dxvk", True]]):
                for sm, pk in ((89, ""), (86, 0), (None, 45)):
                    w = world(**{"installer.install": A(rep_ok), "installer.wants_dxvk": A(True),
                                 "prefs.get": [{"ret": ""}, {"ret": pk}]})
                    yield S(gs, [["enter", gi], ["route", r]] + extra + [["install"]], core=w, init={"sm": sm})
    # the progress repaint, in place or by a redraw
    for pp in (True, False):
        yield S(gs, [["enter", 0], ["post_prog", 5, "a"], ["post_prog", 6, "b"]], view={"paint_progress": pp})
        yield S(gs, [["enter", 0], ["hold", True], ["install"], ["post_prog", 5, "a"], ["release"]],
                view={"paint_progress": pp})
    # answers that arrive for another game
    yield S(gs, [["hold", True], ["enter", 0], ["hold", False], ["enter", 1], ["release"]])
    yield S(gs, [["hold", True], ["enter", 0], ["hold", False], ["enter", 1], ["release"]],
            core=world(**{"dlss.detect": [{"raise": ["OSError", "x"]}, {"ret": SUPPORT}]}))
    for gi in (0, 1):
        crash = {"when": t1, "module": "C:\\x\\y.dll", "exe": "game.exe"}
        w = world(**base_d)
        w.update({"diagnose.analyse": A(rep_n), "wincrash.last_crash": A(crash), "wincrash.describe": A(["c", "d"]),
                  "community.next_route": A("try native"), "diagnose._manifest": A({"path": "feeder"})})
        yield S(gs, [["enter", gi], ["hold", True], ["diagnose"], ["release"], ["hold", False], ["enter", 2],
                     ["release"]], core=w)
        yield S(gs, [["enter", gi], ["hold", True], ["diagnose"], ["release"], ["hold", False], ["install"],
                     ["release"]], core=w)
        yield S(gs, [["enter", gi], ["hold", True], ["route", "native"], ["hold", False], ["enter", 2], ["release"]],
                core=world(**{"community.advice": A(["x"])}))
    # the diagnosis meets Windows' fault record, the logs dated to the fault
    for gi in (0, 1, 2):
        for when in (t1, t40, tm200):
            for man in ({"path": "feeder"}, {"path": "optiscaler"}, {"path": "standalone"}, {"path": "remix"}):
                for rp in (rep_w, rep_n, rep_p, dict(rep_n, route="remix"), dict(rep_w, route="optiscaler"),
                           dict(rep_n, route="feeder", findings=[f_info, {"level": "info", "title": "The likeliest reason: x", "detail": ""}, f_warn])):
                    for mod in ("", gs[gi]["folder"] + "\\bin\\x.dll", "D:\\elsewhere\\x.dll"):
                        crash = {"when": when, "module": mod, "exe": "game.exe"}
                        w = world(**base_d)
                        w.update({"diagnose.analyse": A(rp), "wincrash.last_crash": A(crash),
                                  "wincrash.describe": A(["Windows recorded it", "the detail"]),
                                  "diagnose._manifest": A(man),
                                  "installer._previous_manifest": A({"path": man["path"]}),
                                  "community.record": A({"route": man["path"]})})
                        yield S(gs, [["enter", gi], ["diagnose"], ["share"]], core=w, view={"ask": [True, True]})
    # the module functions with the logs dated to the fault
    for gi in (0, 1, 2):
        for when in (t1, t40, tm200, "2023-11-14 22:13:19", "2023-11-14 22:13:50"):
            for man, other, olog in [({"path": "optiscaler"}, False, None), ({"path": "optiscaler"}, False, "b/OptiScaler.log"),
                                     ({"path": "standalone"}, True, None), ({"path": "standalone"}, False, None),
                                     ({"path": "feeder"}, False, "a/bin/OptiScaler.log")]:
                for inst in (A(1.5), R("ValueError", "x"), A(0)):
                    w = world(**{"diagnose._manifest": A(man), "diagnose.chain._other_standalone": A(other),
                                 "diagnose._opti_log": A(str(base / olog) if olog else None),
                                 "diagnose._installed_at": inst})
                    yield S(gs, [["fns", gi, {"when": when, "module": "m.dll", "exe": "x.exe"}, rep_p]], core=w)
    # small branches
    sup_nod = dict(SUPPORT, native_dlss=False, evidence=[], upscaler="", recommended="feeder")
    out_g = {"name": "Out", "folder": str(base / "g"), "exe": str(base / "g" / "g.exe"),
             "candidates": [str(base / "g" / "g.exe"), str(base / "elsewhere" / "h.exe")], "api": "DX11", "bitness": 64}
    for over, steps, view in [
        ({"dlss.detect": A(sup_nod)}, [["enter", 0], ["route", "optiscaler"], ["set", "keep_dlss", False]], {}),
        ({}, [["enter", 0], ["route", "optiscaler"], ["set", "workres", 40], ["set", "route", "feeder"]], {}),
        ({"installer.other_ngx_hooks": R("OSError", "x")}, [["enter", 0], ["route", "native"]], {}),
        ({"gpu.driver_version": [{"ret": "621.40"}, {"raise": ["OSError", "x"]}]}, [["enter", 0], ["route", "native"]], {}),
        ({"gpu.hdr_on": R("OSError", "x")}, [["enter", 0], ["route", "native"]], {}),
        ({"community.measured_note": R("ValueError", "x")}, [["enter", 0], ["route", "feeder"]], {}),
        ({"mfg.applies": R("OSError", "x")}, [["enter", 0]], {}),
        ({"prefs.get": [{"ret": ""}, {"ret": "abc"}, {"ret": 999}, {"ret": True}, {"ret": "45"}]},
         [["enter", 0], ["enter", 0], ["enter", 0]], {}),
        ({"installer.check_supported": A([False, "no exe"]), "games.enrich": A({})},
         [["enter", 0], ["exe", gs[0]["candidates"][1]]], {}),
        ({"profiles.load": A({"path": "optiscaler", "nr": {"WorkingScale": "inf"}}), "profiles.describe": A([]),
          "pe.detect_api": A(["DX12", "x"])},
         [["enter", 1], ["load_profile", "mine"], ["api", ""], ["route", "feeder"], ["set", "route", "optiscaler"]], {}),
        ({"autopilot.plan": A(["feeder", "optiscaler", "remix"])}, [["enter", 1], ["autopilot"]], {"ask": [True]}),
        ({"anticheat.detect": A({"present": True, "summary": "EAC", "found": "x"})}, [["enter", 0], ["autopilot"]],
         {"ask": [False]}),
        ({"community.fetch": [{"ret": {}}, {"raise": ["OSError", "x"]}], "diagnose.analyse": A(rep_n)},
         [["enter", 0], ["diagnose"]], {}),
        ({"diagnose.analyse": A(rep_w), "autotune.shared": R("ValueError", "x"), "autotune.measure": A(meas),
          "diagnose._tail": A("t"), "autotune.history": A([])}, [["enter", 0], ["diagnose"], ["share"]], {}),
        ({"diagnose.analyse": A(rep_w)}, [["enter", 4], ["diagnose"]], {}),
        ({"diagnose.analyse": A(dict(rep_f, findings=[f_bad])), "wincrash.last_crash": A({"when": t1, "module": "", "exe": "g"}),
          "wincrash.describe": A(["c", "d"])}, [["enter", 0], ["diagnose"]], {}),
    ]:
        yield S(gs + [out_g], steps + [["enter", 6]], core=world(**over), view=view)
    yield S(gs, [["hold", True], ["enter", 0], ["hold", False], ["enter", 1], ["release"]],
            core=world(**{"dlss.detect": [{"ret": SUPPORT}, {"raise": ["OSError", "x"]}]}))
    # the standalone add-on's own log, in a LOCALAPPDATA of the scratch folder
    from . import touch as _t
    import os as _os
    for lad, text in (("lad1", "x\nstandalone session ending\n"), ("lad2", "x\nclean process shutdown\n")):
        lp = _t(base / lad / "RHI" / "Logs" / "standalone-dlssnr.log", text)
        _os.utime(lp, (T0, T0))
        for gi in (0, 1):
            for when in (t1, t40):
                for other in (False, True):
                    w = world(**{"diagnose._manifest": A({"path": "standalone"}),
                                 "diagnose.chain._other_standalone": A(other)})
                    r = S(gs, [["fns", gi, {"when": when, "module": "m.dll"}, rep_p]], core=w)
                    r["lad"] = str(base / lad)
                    yield r
                    w2 = world(**base_d)
                    w2.update({"diagnose.analyse": A(rep_w), "wincrash.last_crash": A({"when": when, "exe": "g.exe"}),
                               "wincrash.describe": A(["c", "d"]), "diagnose._manifest": A({"path": "standalone"}),
                               "diagnose.chain._other_standalone": A(other)})
                    r = S(gs, [["enter", gi], ["diagnose"]], core=w2)
                    r["lad"] = str(base / lad)
                    yield r
    # a ReShade.log with one stamped line, and one with none
    from . import touch
    touch(base / "h" / "ReShade.log", "10:00:00:000 only\n")
    touch(base / "i" / "ReShade.log", "nothing stamped\n\n")
    for d in ("h", "i", "nosuch"):
        yield {"op": "fns", "text": "", "limit": 130, "entry": None, "dir": str(base / d)}

    # ---- this machine's game folders, read only: every read the controller
    # makes of the folder itself is real; every core call is scripted
    if games:
        from core import games as G
        want = {str(d).lower() for d in games}
        real, seen_dirs = [], set()
        for g in G.scan_all():
            try:
                d = str(Path(g.install_dir))
            except Exception:
                continue
            if d.lower() in want and d.lower() not in seen_dirs and Path(d).is_dir():
                seen_dirs.add(d.lower())
                real.append({"name": str(g.name), "folder": str(g.folder), "exe": str(g.exe) if g.exe else None,
                             "candidates": [str(c) for c in g.candidates or []], "api": g.api,
                             "bitness": g.bitness, "kind": g.kind, "exe_warning": g.exe_warning,
                             "api_detected": g.api_detected})
        for i, rg in enumerate(real):
            other = (rg["candidates"] or [None])[-1]
            for r in ROUTES:
                yield S(real, [["enter", i], ["route", r], ["set", "keep_dlss", False], ["set", "opti_proxy", "dxgi.dll"],
                               ["set", "opti_proxy", "nvngx_dlss.dll"]],
                        core=world(**{"optiscaler.is_optiscaler": A(False)}))
            for cr in crashes[:2] + [dict(crash_now, module=str(Path(rg["folder"]) / "x.dll"))]:
                for man in [{"path": "optiscaler"}, {"path": "standalone"}, {"path": "feeder"}]:
                    yield S(real, [["fns", i, cr, rep_p]], core=world(**{"diagnose._manifest": A(man)}))
            w = world(**base_d)
            w.update({"diagnose.analyse": A(rep_w), "wincrash.last_crash": A(crash_now),
                      "wincrash.describe": A(["c", "d"]), "watch.last_sighting": A({"exe": other}),
                      "installer._previous_manifest": A({"exe": "nosuch.exe"}),
                      "installer.install": [{"ret": rep_ok, "events": ev}]})
            yield S(real, [["enter", i], ["install"], ["diagnose"], ["share"], ["start"], ["versions"], ["uninstall"],
                           ["use_seen"]], core=w, view={"ask": [True] * 6})
    yield from requests30(base)


def requests30(base: Path):
    """3.0 on the game page: probe, benchmark, card, code, community line,
    repair / rollback / crash protection, launch arguments, group reset,
    option notes, the built-in DLSS 5 question and every new row."""
    gs = fixtures(base)
    G = len(gs) - 1                       # the built-in DLSS 5 game
    inst = {"path": "feeder", "files": ["dxgi.dll"]}
    beat = {"presents": 1200, "effect_frames": 1100, "techniques": ["dlss5_feed.fx:Feed"],
            "vram_used_mb": 7600, "vram_budget_mb": 8000, "reason": "shutdown"}
    ok_run = {"on": {"avg_ms": 16.4, "p1_low_ms": 25.0, "frames": 3600}, "off": {"avg_ms": 11.1, "frames": 5400},
              "width": 2560, "height": 1440, "api": "d3d11", "seconds": 60, "exe": "game.exe"}
    # ---- every new row, on every route, on every game shape
    for gi in range(len(gs)):
        for r in ROUTES + ["amd"]:
            steps = [["enter", gi], ["route", r], ["set", "vr", True], ["set", "highlight_protect", True],
                     ["set", "opti_build", "y4my4my4m"], ["set", "fps_cap", 60], ["set", "look_mask", 1],
                     ["set", "hp_strength", 20], ["set", "look_tone", 40], ["set", "nr_off", True],
                     ["set", "hud_untouched", True], ["set", "vr_headset", True]]
            for grp in ("setup", "picture", "look", "extras", "nope"):
                steps.append(["reset_group", grp])
            yield S(gs, steps, core=world(**{"dlss.detect": A(dict(SUPPORT, options=ROUTES + ["amd"]))}))
    # ---- the probe's heartbeat
    for d in [None, {}, {"presents": 0}, beat, dict(beat, effect_frames=0), {"vram_used_mb": 100, "vram_budget_mb": 0},
              {"presents": 3, "vram_used_mb": 7000, "vram_budget_mb": 8192}, {"user_verdict": "works", "presents": 9},
              "junk", [1]]:
        for r in ("feeder", "native"):
            yield S(gs, [["enter", 0], ["route", r]], core=world(**{"probe.read": A(d), "diagnose._installed_at": A(T0)}))
    # ---- the benchmark: offered, asked, polled, answered, cancelled, refused
    w_inst = {"installer._previous_manifest": A(inst), "probe.read": A(beat)}
    for answers in ([["pending", None, "p"], ["ok", ok_run, ""]], [["lost", None, "nobody answered"]],
                    [["pending", None, "p"], ["bad", None, "broken file"]], [["ok", {"junk": 1}, ""]], [None],
                    [["pending", None, "p"]]):
        w = world(**w_inst, **{"benchmark.request": A(T0 + 5), "benchmark.remember": A(True),
                               "benchmark.state": [{"ret": ["none", None, "x"]}] + [{"ret": x} for x in answers]})
        yield S(gs, [["enter", 0], ["bench"], ["bench"], ["share"]], core=w)
        yield S(gs, [["enter", 0], ["hold", True], ["bench"], ["bench_cancel"], ["release"], ["hold", False]], core=w)
    for exc in (R("BenchError", "no exe"), R("ValueError", "bad seconds"), R("OSError", "disk")):
        yield S(gs, [["enter", 0], ["bench"]], core=world(**w_inst, **{"benchmark.request": exc}))
    yield S(gs, [["enter", 0], ["set", "probe", False], ["bench"]], core=world(**w_inst))
    # the benchmark measures DLSS 5 only where it is a ReShade technique
    for r in ROUTES + ["amd"]:
        yield S(gs, [["enter", 0], ["route", r], ["bench"], ["bench"]],
                core=world(**w_inst, **{"benchmark.request": A(T0 + 5),
                                        "benchmark.state": [{"ret": ["pending", None, "p"]}] * 3}))
    # the probe gave up: its heartbeat's own words, not 15 minutes of waiting
    import time as _t
    iso = lambda s: _t.strftime("%Y-%m-%dT%H:%M:%S.000Z", _t.gmtime(s))
    for heart in ({"bench_state": "failed", "written_utc": iso(T0 + 30), "bench_msg": "effects did not run in the effects-on half - is a technique enabled?"},
                  {"bench_state": "failed", "written_utc": iso(T0 + 30)},
                  {"bench_state": "failed", "written_utc": iso(T0 + 6), "bench_msg": "the last run's"},
                  {"bench_state": "running_on", "written_utc": iso(T0 + 30)}, None, "junk"):
        yield S(gs, [["enter", 0], ["bench"], ["bench"], ["bench"]],
                core=world(**{"installer._previous_manifest": A(inst), "benchmark.request": A(T0 + 5),
                              "benchmark.state": [{"ret": ["pending", None, "p"]}] * 4,
                              "probe.read": [{"ret": beat}] + [{"ret": heart}] * 4}))
    yield S(gs, [["enter", 2], ["bench"]], core=world(**w_inst))
    yield S(gs, [["enter", 0]], core=world(**w_inst, **{"benchmark.state": A(["ok", ok_run, ""])}))
    # ---- the share card
    for ans in (A("C:\\Users\\x\\Pictures\\DLSS5-Autopilot\\game-card-1.png"), R("CardError", "No font"),
                R("OSError", "disk full")):
        for gd in (A(["RTX", 89]), A(None)):
            yield S(gs, [["enter", 0], ["card"]], core=world(**w_inst, **{"sharecard.make": ans, "gpu.detect": gd}),
                    view={"open_url": "no browser"} if ans[0].get("ret") and gd[0]["ret"] is None else None)
    yield S(gs, [["enter", 3], ["card"]], core=world(**w_inst))
    # ---- the settings code
    for sets in (None, {}, {"wa": 75, "pr": 2}, {"bogus": 1}, "x"):
        for r in ("feeder", "optiscaler", "remix", "native"):
            yield S(gs, [["enter", 0], ["route", r], ["copy_code"]],
                    core=world(**{"community.settings_of": A(sets)}))
    for code in (None, "", "   ", "hello", "D5-", "D5-ZZZZ", setcode.encode("optiscaler", {"wa": 70, "pr": 2}),
                 setcode.encode("feeder", {"wa": 75}), setcode.encode("remix", {}), setcode.encode("amd", {}),
                 setcode.encode("feeder", {"wa": 75}).lower()):
        for page in (A({"workres": 70, "nr_preset": 2, "opti_build": "y4my4my4m"}), A({"workres": 75, "fg": True}),
                     A(None)):
            yield S(gs, [["enter", 0], ["paste_code", code] if code is not None else ["paste_code"]],
                    core=world(**{"community.page_settings": page}), view={"ask_text": ["D5-1"]})
    yield S(gs, [["enter", 0], ["busy", True], ["paste_code", "D5-x"], ["busy", False]])
    # ---- the foveated route: its rows into Options.fov, its record back into the rows
    fov_sup = A(dict(SUPPORT, options=["feeder", "native", "foveated"]))
    yield S(gs, [["enter", 0], ["route", "foveated"], ["set", "fov_scale", 55], ["set", "fov_preset", 3],
                 ["set", "fov_passes", 2], ["set", "fov_foveated", False], ["reset_group", "foveated"],
                 ["set", "fov_scale", 100], ["route", "native"]],
            core=world(**{"dlss.detect": fov_sup}))
    for fov in ({"NrWorkingScale": 0.55, "NrPreset": 3, "NrPasses": 2, "NrFoveated": False},
                {"NrWorkingScale": 0.125, "NrPreset": 9, "NrPasses": True, "NrFoveated": 1},
                {"NrWorkingScale": 1.5, "NrPreset": -1, "NrFoveated": "yes"}, {}, {"NrWorkingScale": True}):
        yield S(gs, [["enter", 0]],
                core=world(**{"dlss.detect": fov_sup,
                              "installer._previous_manifest": A({"path": "foveated", "files": ["dxgi.dll"]}),
                              "installer.options_from_manifest": A({"path": "foveated", "fov": fov})}))
    # ---- the game with its launch arguments, for other launchers
    vdfs = ["C:/Steam/userdata/1/config/shortcuts.vdf", "C:/Steam/userdata/2/config/shortcuts.vdf"]
    for running in (A(True), A(False), R("OSError", "no procs")):
        for files in (A([]), A(vdfs[:1]), A(vdfs), A(None)):
            for ans in (A([True, "Added it to Steam"]), [{"ret": [True, "one"]}, {"ret": [True, "two"]}],
                        A([False, "Close Steam first:\n1. quit\n2. press again"]), A("x"), R("OSError", "denied")):
                yield S(gs, [["enter", 0], ["steam"]],
                        core=world(**{"autopilot.steam_running": running, "autopilot.shortcut_files": files,
                                      "autopilot.steam_shortcut": ans}))
    yield S(gs, [["enter", 0], ["busy", True], ["steam"], ["busy", False]])
    for line in (A('"C:/g/game.exe" -dx11'), A(""), A(None), R("OSError", "x")):
        yield S(gs, [["enter", 0], ["copy_launch", "line"]], core=world(**{"autopilot.launch_line": line}))
    for act in (A({"Type": "File", "Path": "C:/g/game.exe", "Arguments": "-dx11", "WorkingDir": "C:/g"}), A({}),
                A([1]), A({"Type": "File", "Arguments": 7}), R("ValueError", "x")):
        yield S(gs, [["enter", 0], ["copy_launch", "playnite"]], core=world(**{"autopilot.playnite_action": act}))
    # ---- 3.0 gate: own files, another proxy name, the graphics cards, the
    # untried routes, the benchmark across entries, nr_off never shared
    from . import touch as _touch
    hb = base / "h"
    _touch(hb / "game.exe", b"MZ")
    _touch(hb / "dlss5-bench-request.json", '{"seconds": 60, "utc": %d}' % (T0 + 5))
    hotel = {"name": "Hotel", "folder": str(hb), "exe": str(hb / "game.exe"), "api": "DX11", "bitness": 64}
    gh = gs + [hotel]
    H_ = len(gh) - 1
    for r in ("feeder", "optiscaler", "native", "foveated", "remix"):
        for probs in (A(""), [{"ret": "Your own file is 32-bit"}, {"ret": ""}], R("OSError", "gone")):
            yield S(gs, [["enter", 0], ["route", r], ["pick_own", "own_dlssnr"], ["pick_own", "own_feeder"],
                         ["pick_own", "own_optiscaler"], ["pick_own", "own_reshade"], ["clear_own", "own_feeder"],
                         ["pick_own", "own_nope"], ["set", "dxvk", True], ["pick_own", "own_reshade"],
                         ["preview"]],
                    core=world(**{"installer.own_file_problem": probs,
                                  "installer.preview_lines": A(["  dxgi.dll  <- ReShade"])}),
                    view={"pick_file": ["C:/x/nvngx_dlssnr.dll", "C:/x/DLSS5-Feeder.addon64", "", "C:/x/ReShade64.dll",
                                        "C:/x/ReShade64.dll"]})
    yield S(gs, [["enter", 0], ["busy", True], ["pick_own", "own_dlssnr"], ["busy", False]],
            view={"pick_file": ["C:/x/nvngx_dlssnr.dll"]})
    for own in ({"dlssnr": "C:/x/nvngx_dlssnr.dll", "feeder": "C:/x/f.addon64"}, {"reshade": 7}, "junk", {}):
        for path in ("feeder", "optiscaler"):
            yield S(gs, [["enter", 0]],
                    core=world(**{"installer._previous_manifest": A({"path": path, "files": ["dxgi.dll"]}),
                                  "installer.options_from_manifest": A({"path": path, "own_files": own})}))
    # the game ran and never loaded the proxy
    for alt in (A(["d3d11.dll", "The game ran and never loaded dxgi.dll."]), A(["", ""]), A("x"),
                R("OSError", "no record")):
        for path, r in (("feeder", "feeder"), ("optiscaler", "optiscaler"), ("feeder", "native")):
            yield S(gs, [["enter", 0], ["route", r], ["alt_proxy"]],
                    core=world(**{"installer._previous_manifest": A({"path": path, "files": ["dxgi.dll"]}),
                                  "installer.alternate_proxy": alt}))
    yield S(gs, [["enter", 0], ["busy", True], ["alt_proxy"], ["busy", False]],
            core=world(**{"installer._previous_manifest": A(inst),
                          "installer.alternate_proxy": A(["d3d11.dll", "why"])}))
    # the PC's graphics cards
    one = {"name": "NVIDIA GeForce RTX 4060 Ti", "vendor": "NVIDIA", "vram_mb": 8188, "arch": "Ada (RTX 40)"}
    igp = {"name": "", "vendor": "AMD", "vram_mb": 512, "arch": None}
    for cards in (A([one]), A([one, igp]), A([one, "junk", {"vram_mb": True}]), A([]), A("x"), R("OSError", "dxgi")):
        for sec in (A({"why": "Not possible with the current components."}), A(None), R("ValueError", "x")):
            yield S(gs, [["enter", 0]], core=world(**{"gpu.list_adapters": cards, "gpu.second_gpu_nr": sec}))
    # the routes nobody has tried here
    for names in (A(["bridge", "native"]), A([]), A("x"), R("OSError", "x")):
        for note in (A("Nobody has shared a result for bridge in this game yet."), A("")):
            yield S(gs, [["enter", 0], ["route", "native"], ["route", "bridge"]],
                    core=world(**{"community.fetch": A({"games": {}}), "community.untried_routes": names,
                                  "community.untried_note": note}))
    # the benchmark: polled again after leaving the page, one chain, its
    # result once; the probe's 'stalled' with the time; an ok run kept once
    pend = [{"ret": ["pending", None, "p"]}] * 6 + [{"ret": ["ok", ok_run, ""]}]
    w_h = {"installer._previous_manifest": A({"path": "feeder", "files": ["dxgi.dll", "dlss5-probe.addon64"]}),
           "probe.read": A(beat), "benchmark.remember": A(True)}
    yield S(gh, [["enter", H_], ["enter", 0], ["enter", H_], ["bench"], ["bench"], ["bench"]],
            core=world(**w_h, **{"benchmark.state": pend}))
    yield S(gh, [["enter", H_], ["hold", True], ["enter", 0], ["enter", H_], ["release"], ["hold", False],
                 ["bench"], ["bench"]], core=world(**w_h, **{"benchmark.state": pend}))
    ok_utc = dict(ok_run, utc=T0 + 100, work_area=80)
    for hist in (A([]), A([{"at": T0 + 50}]), A([{"at": T0 + 200}]), A("x"), R("OSError", "x")):
        yield S(gh, [["enter", H_]], core=world(**w_h, **{"benchmark.state": A(["ok", ok_utc, ""]),
                                                          "autotune.history": hist}))
    for files in (["dxgi.dll"], ["dxgi.dll", "Sub\\dlss5-probe.addon32"], "x"):
        yield S(gh, [["enter", H_], ["bench"]],
                core=world(**{"installer._previous_manifest": A({"path": "feeder", "files": files}),
                              "benchmark.request": A(T0 + 5)}))
    for d in (dict(beat, reason="running", last_present_utc="2023-11-14T22:13:00.000Z"),
              dict(beat, reason="running", last_present_utc="2023-11-14T22:10:00.000Z")):
        for path in ("feeder", "native"):
            yield S(gs, [["enter", 0], ["route", "optiscaler"]],
                    core=world(**{"probe.read": A(d), "diagnose._installed_at": A(T0),
                                  "installer._previous_manifest": A({"path": path, "files": ["dxgi.dll"]})}))
    # 'test without DLSS 5' is never shared as the route's result
    for man in ({"path": "feeder", "nr_off": True}, {"path": "feeder"}):
        for opt in ({"path": "feeder", "nr_off": True}, {"path": "feeder"}, None):
            yield S(gs, [["enter", 0], ["result", {"kind": "diagnosis"}], ["share"]],
                    core=world(**{"installer._previous_manifest": A(man), "diagnose._manifest": A(man),
                                  "installer.options_from_manifest": A(opt)}))
    # the site's address: its own index first (a name taken twice gets the
    # exe's name added there), the cached copy when it cannot be reached,
    # compat_page's rule without either
    (base / "cache").mkdir(exist_ok=True)
    idx = '{"games": [{"s": "alpha-game", "n": "Alpha", "x": "game.exe"}, {"s": "", "x": "b.exe"}, 7]}'
    for fetch in (A(idx), A(""), A("{broken"), A('{"games": "x"}'), R("OSError", "offline")):
        for entry in (A({"name": "Alpha", "routes": {}}), A({"name": "!!!", "routes": {}}), A({"routes": {}}), A(None)):
            yield S(gs, [["enter", 0], ["enter", 1]],
                    core=world(**{"net.fetch_text": fetch, "net.cache_dir": A(str(base / "cache")),
                                  "community.for_game": entry}))
        # ---- what the probe saw on each autopilot launch (Attempt.drawing)
    for dr in ("drawing", "no-frames", "frames-no-feed", "", "junk"):
        for note in ("", "started it"):
            out = {"attempts": [{"route": "feeder", "ours": ["dxgi.dll"], "drawing": dr, "note": note},
                                {"route": "native", "ours": [], "drawing": dr}], "ok": dr == "drawing",
                   "installed": "feeder"}
            yield S(gs, [["enter", 0], ["autopilot"]], core=world(**{"autopilot.run": A(out)}))
    # ---- a session marked as working records its versions
    rep_ok = {"verdict": "Working. DLSS 5 ran.", "ran": True, "findings": [], "log_time": "", "never_ran": False,
              "route": "feeder"}
    for rw in (A({"versions": {"feeder": "2.1.0"}}), A({}), R("OSError", "disk")):
        yield S(gs, [["enter", 0], ["diagnose"], ["share"]],
                core=world(**{"installer._previous_manifest": A(inst), "diagnose.analyse": A(rep_ok),
                              "installer.remember_working": rw}), view={"ask": [False]})
    yield S(gs, [["enter", 0], ["diagnose"]],
            core=world(**{"installer._previous_manifest": A(inst),
                          "diagnose.analyse": A({"verdict": "Not working: nothing loaded.", "ran": False, "findings": [], "log_time": "", "never_ran": True, "route": "feeder"})}))
    # ---- the community line and the site
    ent = {"name": "Alpha Game", "routes": {"feeder": {"worked": 3, "failed": 1}, "native": {"worked": 1}}}
    for fg in (A(ent), A(None), A({"routes": {}}), A({"name": 5, "routes": {"x": {"worked": 1}}})):
        for gi in (0, G):
            w = world(**{"community.fetch": A({"games": {"a": ent}}), "community.for_game": fg,
                         "community.cached": A({"games": {}})})
            yield S(gs, [["enter", gi], ["route", "native"], ["site"]], core=w,
                    view={"open_url": "blocked"} if gi == G else None)
    # ---- repair, rollback, crash protection
    for up in (A({"offer": True, "text": "The game updated and took dxgi.dll out."}), A({"offer": False}), A("x"),
               R("OSError", "gone")):
        for rep_ in (A({"written": ["a"], "notes": [], "warnings": [], "skipped": []}), R("InstallError", "nope"),
                     R("ValueError", "k")):  # a KeyError str()s with quotes only in Python
            yield S(gs, [["enter", 0], ["repair"], ["busy", True], ["repair"]],
                    core=world(**w_inst, **{"installer.game_updated": up, "installer.repair": rep_}))
    failed = {"kind": "diagnosis", "ok": False, "title": "it did not work"}
    for wv in (A(["4.55"]), A([])):
        for chk in (A({"ok": True, "text": "Go back to feeder 2.1.0?"}), A({"ok": False, "text": "no record"}),
                    A(None), R("OSError", "denied")):
            for ask in ([True], [False]):
                yield S(gs, [["enter", 0], ["result", failed], ["rollback"]],
                        core=world(**w_inst, **{"installer.worked_versions": wv, "installer.rollback_check": chk,
                                                "installer.rollback": A({"written": ["a"], "notes": [],
                                                                         "warnings": [], "skipped": []})}),
                        view={"ask": ask})
    yield S(gs, [["enter", 0], ["result", {"kind": "diagnosis", "ok": True}], ["rollback"]],
            core=world(**w_inst, **{"installer.worked_versions": A(["x"])}))
    for co in (A({"offer": True, "text": "It crashed on launch. Install with DLSS 5 off?"}), A({"offer": False, "text": "t"}),
               A({"offer": True, "text": ""}), A(None)):
        yield S(gs, [["enter", 0], ["nr_off_install"], ["diagnose"]],
                core=world(**w_inst, **{"installer.crash_offer": co, "diagnose.analyse": A({"verdict": "It never ran.", "ran": False, "findings": [], "log_time": "", "never_ran": True, "route": "feeder"})}))
    # ---- launch arguments
    for kept in (A("-dx11 -windowed"), A(""), R("ValueError", "too long")):
        for typed in (["-dx11 -windowed"], [None], [""]):
            yield S(gs, [["enter", 0], ["launch_args"]],
                    core=world(**{"prefs.launch_args": A("-old"), "prefs.set_launch_args": kept}),
                    view={"ask_text": typed})
    yield S(gs, [["enter", 4], ["launch_args"]])
    # ---- the built-in DLSS 5 question, on install and autopilot
    for ask in ([True, True], [False], [True, False]):
        yield S(gs, [["enter", G], ["install"], ["install"]], view={"ask": ask})
        yield S(gs, [["enter", G], ["autopilot"]], view={"ask": ask})
    yield S(gs, [["enter", G], ["install"]], core=world(**{"anticheat.detect": A({"present": True, "summary": "EAC",
                                                                                 "found": "EasyAntiCheat.exe"})}),
            view={"ask": [True, False]})
    # ---- a foreign foveated hook in the folder
    yield S(gs, [["enter", 0]], core=world(**{"pe.cheeky_warning": A("Cheeky's VR hook is in this folder.")}))
    # ---- option notes
    for k, vs in (("opti_build", ["", "y4my4my4m", "wilsjo2", "janblade", "nope"]), ("nr_preset", [0, 2, 4, 25, 99]),
                  ("preset", [0, 1, 2, 3, 99]), ("nr_passes", [0, 2, 3, 4]), ("fps_cap", [0, 60, True])):
        r = "feeder" if k == "preset" else "optiscaler"
        yield S(gs, [["enter", 0], ["route", r]] + [["set", k, x] for x in vs])
    # ---- a record carrying every 3.0 field, seeded into the page
    for look in ({"LocalToneStrength": 40, "SkinStructureStrength": 101, "AutoMask": 1}, {"AutoMask": True}, "x", None):
        for path in ("feeder", "renodx", "optiscaler"):
            opt = {"path": path, "probe": False, "nr_off": True, "hud_untouched": True, "vr_headset": True,
                   "fps_cap": 72, "highlight_protect": True, "highlight_strength": 30, "highlight_threshold": 99,
                   "look": look, "vr": True, "opti_build": "y4my4my4m"}
            yield S(gs, [["enter", 0]], core=world(**{"installer._previous_manifest": A({"path": path, "files": ["x"]}),
                                                      "installer.options_from_manifest": A(opt)}))


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
class _SafeNet:
    """ctl-disk-full twin: a disk check that raises is "not full", a message
    that raises gives the install's own traceback (the one being handled)."""
    def __init__(self, inner):
        self._inner = inner

    def __getattr__(self, name):
        f = getattr(self._inner, name)
        if name == "is_disk_full":
            def full(*a, **k):
                try:
                    return f(*a, **k)
                except Exception:
                    return False
            return full
        if name == "disk_full_message":
            def msg(*a, **k):
                try:
                    return f(*a, **k)
                except Exception:
                    pass
                return traceback.format_exc()
            return msg
        return f


def _twin_run(req, which):
    g = globals()
    old_stubs = g["stubs"]
    if "ctl-disk-full" in which:
        def st(h, lad=None):
            s = old_stubs(h, lad)
            s["net"] = _SafeNet(s["net"])
            return s
        g["stubs"] = st
    try:
        return py_answer(req)
    finally:
        g["stubs"] = old_stubs


# ctl-fault-folder was fixed in core/ (2026-12-13): its fixture questions
# (a sibling "bin2") are plain questions now, Python must equal Rust.
_IDS = ("ctl-disk-full",)


def py_fixed(req):
    if req.get("op") not in ("script", "fns"):
        return None
    ans = _twin_run(req, _IDS)
    orig = py_answer(req)
    if ans == orig:
        return None
    for fid in _IDS:
        if _twin_run(req, (fid,)) != orig:
            return {"id": fid, "ans": ans}
    return {"id": "+".join(_IDS), "ans": ans}
