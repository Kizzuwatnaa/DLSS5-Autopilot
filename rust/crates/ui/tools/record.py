r"""Record what Python's real window asks its core, as a fixture for ui-pages.

    python record.py --script STATES.json --out DIR [--calls C.json ...] [--scale 1.0 --size 1400x900]

Builds the sandbox library (tk_pages.LIBRARY), wraps the core functions the
controllers call (installer.*, dlss.detect, gpu.*, community.*, library.*,
art.*, covers.*, anticheat.detect, diagnose.*, games.*, ...) with recorders,
runs the real core.ui App through the state script (tk_pages.Driver, real
events) and writes:

  DIR/fixture.json        {"games", "prefs", "answers", "clock"} for ui-pages
  DIR/fixture-empty.json  the same with no saved library (the empty state)
  DIR/rs-script.json      the state script with {"fake": ...} steps put in
                          where the Python answers changed (per game on
                          "open", the installer's story before its click)
  DIR/record.json         what could not be resolved or recorded

Values are converted the way fake.rs reads them: dataclass -> dict,
tuple/set -> list, Path -> str, a library game -> {"g": i}. What Python
reads from this machine (the GPU, its driver) is recorded, never invented.
`--calls` adds the names a ui-pages run asked for (its --calls dump) to the
recorded set.
"""
from __future__ import annotations

import argparse
import dataclasses
import enum
import importlib
import inspect
import json
import os
import sys
import threading
import time
from pathlib import Path, PurePath

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import tk_pages as TP  # noqa: E402  (puts src and _tools on the path)
from ui_sandbox import Sandbox  # noqa: E402

# Every name the Rust controllers call (fake.rs, ctl_game/HANDOFF.md "Core",
# winapp/pages). Names Python has no function for are listed in record.json.
NAMES = """
anticheat.detect art.find art.peek art.choose art.reset art.retry art.forget
autopilot.may_start autopilot.plan autopilot.plan_reasons autopilot.start autopilot.summary
autotune.cost_lines autotune.history autotune.measure autotune.ran_at_exact autotune.remember autotune.shared
autotune.suggest autotune.written_after
community.advice community.cached community.class_line community.driver_note community.for_game
community.issue_url community.measured_note community.next_route community.record
components.check components.summary components.stale_counts
covers.undecided
diagnose._installed_at diagnose._last_feed_session diagnose._last_run diagnose._manifest diagnose._opti_log
diagnose._tail diagnose.analyse diagnose.windows_crash diagnose.chain._other_standalone
dlss.detect
du.load_cache du.scan du.anticheat_info du.running du.held du.newest du.restore
games._recorded_exe games.api_override games.enrich games.quick_scan games.scan_all games.manual
games.same_exe_once
gpu.detect gpu.driver_version gpu.hdr_on gpu.no_dlss_here gpu.other_vendor gpupref.hybrid gpupref.other_gpu
installer._previous_manifest installer.check_supported installer.install installer.last_failure
installer.machine_leftover_text installer.options_from_manifest installer.other_ngx_hooks installer.plan
installer.preview installer.preview_lines installer.reliability installer.wants_dxvk
library.load
lookout.set_games lookout.count
mfg.applies net.is_disk_full optiscaler.is_optiscaler
ownfg.available ownfg.forgotten ownfg.identify
pe.detect_api prefs.find_renodx prefs.is_renodx_sf prefs.vulkan_games_or_none
profiles.describe profiles.is_builtin profiles.list_profiles
reengine.detected reshade_ini.overlay_key_name
sources.feeder_releases sources.last_fallback sources.rhi_catalog
video.known video.default_dir video.has_ffmpeg video.list_cameras video.list_screens video.clipboard_url
vulkan.machine_leftover watch.last_sighting watch.procs wincrash.describe wincrash.last_crash
remixlist.BUILT_IN remixlist.MODS remixlist.MORE remixlist.for_library
openxr.existing_registration
""".split()
# not recorded: the fake answers them itself (prefs.get from the fixture's
# prefs, time.time from its clock) or they only write (log.*, prefs.set_,
# library.save, *.save_cache)
SKIP = {"prefs.get", "prefs.set_", "prefs.set", "time.time", "log.exception", "log.write", "library.save",
        "du.save_cache", "du.set_held", "watch.Recorder", "watch.Recorder.add", "imaging.picture",
        "imaging.exe_icon", "library.FILE.is_file", "app.report_bug", "app.to_clipboard", "reportout.save_zip"}
ALIAS = {"du": "core.dlssupdate", "art": "core.ui.art", "imaging": "core.ui.imaging", "lookout": "core.lookout.Lookout",
         "ctl_game": "core.ui.ctl_game", "diagnose.chain": "core.diagnose.chain"}
# the calls whose answer must be in place before the click that makes them
ACTIONS = {"installer.install", "installer.uninstall", "autopilot.run", "du.update", "du.restore"}
# never asked outside the walk: they write, start or launch something
WRITES = {"art.choose", "art.reset", "art.retry", "art.forget", "autopilot.start", "autotune.remember",
          "community.record", "feedcfg.write", "games.set_api_override", "games.set_bitness_override",
          "lookout.start", "lookout.stop", "optiscaler.enable_nr", "ownfg.forget", "ownfg.store",
          "prefs.remember_renodx", "profiles.delete", "profiles.save", "du.update", "du.restore", "du.set_held",
          "video.launch", "video.play_url", "video.start_webcam", "video.start_screen", "video.stop_webcam",
          "video.prepare", "video.ensure_ffmpeg", "video.download", "video.process", "video.toggle_nr",
          "selfupdate.apply_and_restart", "selfupdate.settle", "reportout.save_zip"}
# answers that change on every call (the machine's process list): the first one stands
VOLATILE = {"watch.procs"}
CB = {"on_step": "step", "on_prog": "prog", "on_log": "log", "log": "log"}


# ---------------------------------------------------------------- converting
class Conv:
    def __init__(self, games):
        self.games = games

    def gi(self, g):
        for i, x in enumerate(self.games):
            if x is g or (str(x.folder) == str(g.folder) and str(x.exe) == str(g.exe)):
                return i
        return None

    def game_fields(self, g):
        return {f.name: self(getattr(g, f.name), 1) for f in dataclasses.fields(g)
                if f.name not in ("emu", "candidates")}

    def __call__(self, v, depth=0):
        from core import games
        if depth > 14:
            return None
        if v is None or isinstance(v, (bool, int, str)):
            return v
        if isinstance(v, float):
            return v if v == v and abs(v) != float("inf") else None
        if isinstance(v, games.Game):
            i = self.gi(v)
            return {"g": i} if i is not None else {"new": self.game_fields(v)}
        if isinstance(v, PurePath):
            return str(v)
        if isinstance(v, enum.Enum):
            return self(v.value, depth + 1)
        if dataclasses.is_dataclass(v) and not isinstance(v, type):
            d = {f.name: self(getattr(v, f.name), depth + 1) for f in dataclasses.fields(v)}
            # properties are read like fields (anticheat's present/summary/found)
            for n in dir(type(v)):
                if not n.startswith("_") and n not in d and isinstance(getattr(type(v), n, None), property):
                    try:
                        d[n] = self(getattr(v, n), depth + 1)
                    except Exception:
                        pass
            return d
        if isinstance(v, dict):
            return {(k if isinstance(k, str) else str(k)): self(x, depth + 1) for k, x in v.items()}
        if isinstance(v, (list, tuple)):
            return [self(x, depth + 1) for x in v]
        if isinstance(v, (set, frozenset)):
            return sorted((self(x, depth + 1) for x in v), key=repr)
        if isinstance(v, (bytes, bytearray)):
            return None
        if hasattr(v, "_asdict"):
            return self(v._asdict(), depth + 1)
        if hasattr(v, "__dict__") and not callable(v):
            return {k: self(x, depth + 1) for k, x in vars(v).items() if not k.startswith("_")}
        return None


def shaped(name, res, args, conv: Conv, extra):
    """The answer in the shape fake.rs reads for this call."""
    c = conv
    if name == "library.load":
        if res is None:
            return None
        gs, rows, changed = res
        return {"games": c(gs), "rows": [[[f, e], c(r)] for (f, e), r in rows.items()], "changed": c(changed)}
    if name == "games.quick_scan":
        gs, fresh = res
        return {"gs": c(gs), "fresh": c(fresh), "progress": []}
    if name == "games.scan_all":
        return {"gs": c(res), "progress": []}
    if name == "games.same_exe_once":
        src = list(args[0]) if args else []
        return [next((i for i, x in enumerate(src) if x is g), 0) for g in res]
    if name == "games.enrich":
        before = extra.get("before") or {}
        after = c.game_fields(args[0])
        return {"set": {k: v for k, v in after.items() if before.get(k) != v}}
    if name == "video.prepare":
        return {"g": c(res), "prog": [], "log": []}
    if name == "du.scan":
        return [{"rel": e.rel, "family": e.family, "version": e.version, "state": e.state,
                 "original": e.original, "label": e.label, "backup": bool(e.backup)} for e in res]
    if name == "du.update":
        return {"rep": c(res), "prog": extra.get("prog2", [])}
    if name == "diagnose.analyse":
        return {"ran": bool(res.ran), "verdict": res.verdict, "route": res.route,
                "findings": [[f.level, f.title, f.detail] for f in res.findings], "never_ran": bool(res.never_ran)}
    if name in ("installer.install", "installer.uninstall"):
        return {"cb": extra.get("cb", []), "ret": c(res)}
    return c(res)


# ---------------------------------------------------------------- recording
class Recorder:
    def __init__(self, games):
        self.conv = Conv(games)
        self.games = games
        self.lock = threading.Lock()
        self.records: list = []          # (step, key, value)
        self.step = lambda: 0
        self.unresolved: list[str] = []
        self.failed: dict[str, str] = {}
        self.consts: dict = {}

    def keys(self, name, args):
        from core import games
        out = [name]
        if args:
            a0 = args[0]
            if isinstance(a0, games.Game):
                out.append(f"{name}@G:{a0.name}")
            elif isinstance(a0, (str, PurePath)):
                out.append(f"{name}@{a0}")
        return out

    def game_of(self, args):
        """The library game a call is about (a Game argument, or a path inside its folder)."""
        from core import games
        for a in args:
            if isinstance(a, games.Game):
                return self.conv.gi(a)
        for a in args:
            if isinstance(a, (str, PurePath)) and a:
                s = str(a).lower()
                for i, g in enumerate(self.games):
                    if s.startswith(str(g.folder).lower()):
                        return i
        return None

    def put(self, name, args, value, step=None):
        step = self.step() if step is None else step
        gi = self.game_of(args)
        with self.lock:
            for k in self.keys(name, args):
                self.records.append((step, k, value, gi))

    def wrap(self, name, fn, method=False):
        rec = self

        def wrapped(*a, **kw):
            args = a[1:] if method else a
            at = rec.step()
            extra = {}
            if name == "games.enrich" and args:
                extra["before"] = rec.conv.game_fields(args[0])
            cb, last = [], [time.monotonic()]

            def hook(kind, f):
                def h(*x):
                    now = time.monotonic()
                    gap = int((now - last[0]) * 1000)
                    last[0] = now
                    # a long pause is the "hold" story: ui-pages sleeps there so a capture lands mid-progress
                    cb.append([kind, rec.conv(list(x)), 6000 if gap > 1000 else 0])
                    return f(*x)
                return h
            if name in ("installer.install", "installer.uninstall", "optiscaler.enable_nr"):
                for k, kind in CB.items():
                    if callable(kw.get(k)):
                        kw[k] = hook(kind, kw[k])
                extra["cb"] = cb
            try:
                res = fn(*a, **kw)
            except Exception as e:
                try:
                    rec.put(name, args, {"raise": type(e).__name__, "msg": str(e)}, at if name in ACTIONS else None)
                except Exception:
                    pass
                raise
            try:
                rec.put(name, args, shaped(name, res, args, rec.conv, extra), at if name in ACTIONS else None)
            except Exception as e:
                rec.failed[name] = f"{type(e).__name__}: {e}"
            return res
        wrapped.__wrapped__ = fn
        return wrapped

    def resolve(self, name):
        """(owner, attribute, is_method) for a dotted name, or None."""
        parts = name.split(".")
        for n in range(len(parts) - 1, 0, -1):
            head = ".".join(parts[:n])
            base = ALIAS.get(head, f"core.{head}")
            obj = None
            try:
                obj = importlib.import_module(base)
            except ImportError:
                mod, _, cls = base.rpartition(".")
                try:
                    obj = getattr(importlib.import_module(mod), cls)
                except Exception:
                    obj = None
            if obj is None:
                continue
            rest = parts[n:]
            for p in rest[:-1]:
                obj = getattr(obj, p, None)
                if obj is None:
                    break
            if obj is not None and hasattr(obj, rest[-1]):
                return obj, rest[-1], isinstance(obj, type)
        return None

    def install(self, names):
        for name in names:
            if name in SKIP:
                continue
            r = self.resolve(name)
            if r is None:
                self.unresolved.append(name)
                continue
            owner, attr, method = r
            fn = getattr(owner, attr)
            if isinstance(fn, type):
                continue
            if not callable(fn):
                self.consts[name] = (owner, attr)
                continue
            static = method and isinstance(inspect.getattr_static(owner, attr), staticmethod)
            w = self.wrap(name, fn, method and not static)
            if static:
                w = staticmethod(w)
            try:
                setattr(owner, attr, w)
            except (AttributeError, TypeError):
                self.unresolved.append(name)
                continue
            # the same function imported by name elsewhere (from .x import f)
            for m in list(sys.modules.values()):
                if getattr(m, "__name__", "").startswith("core") and m is not owner and getattr(m, attr, None) is fn:
                    try:
                        setattr(m, attr, w)
                    except Exception:
                        pass

    def constants(self):
        for name, (owner, attr) in self.consts.items():
            self.put(name, (), self.conv(getattr(owner, attr)))


# ---------------------------------------------------------------- the fixture
def first_answers(records):
    out = {}
    for _s, k, v, _g in records:
        out.setdefault(k, [v])
    return out


def rs_script(steps, records, games, answers):
    """The state script for ui-pages, with the answers that changed put in."""
    cur = {k: v[0] for k, v in answers.items()}
    by_step: dict = {}
    for s, k, v, g in records:
        by_step.setdefault(s, []).append((k, v, g))
    out = []

    def fake(pairs):
        d = {}
        for k, v in pairs:
            if k.split("@", 1)[0] in VOLATILE:
                continue
            if json.dumps(cur.get(k), sort_keys=True) != json.dumps(v, sort_keys=True):
                cur[k] = v
                d[k] = [v]
        if d:
            out.append({"fake": d})

    for k, s in enumerate(steps):
        here = by_step.get(k, [])
        if "open" in s:
            gi = s["open"]
            name = games[gi].name if gi < len(games) else ""
            # the controller passes this game as an object: its answers become the plain ones
            after, before = {}, {}
            for s2, key, v, g in records:
                base, _, per = key.partition("@")
                if not ((not per and g == gi) or per == f"G:{name}"):
                    continue
                if s2 >= k:
                    after.setdefault(base, v)
                else:
                    before[base] = v
            fake(list(dict(before, **after).items()))
        fake([(key, v) for key, v, _g in here if key.split("@", 1)[0] in ACTIONS])
        rest = [(key, v) for key, v, g in here if key.split("@", 1)[0] not in ACTIONS and (g is None or "@" in key)]
        if "until" in s or "wait" in s:
            # what a running job answered while Python waited: ui-pages needs it to get there
            fake(rest)
            rest = []
        out.append(s)
        fake(rest)
    return out


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--script", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--calls", action="append", default=[])
    ap.add_argument("--scale", type=float, default=1.0)
    ap.add_argument("--size", default="1400x900")
    ap.add_argument("--pos", default="10,10")
    ap.add_argument("--show", action="store_true", help="leave the window on screen while it records")
    a = ap.parse_args()
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    names = list(NAMES)
    for p in a.calls:
        try:
            for c in json.loads(Path(p).read_text(encoding="utf8")):
                n = c[1] if c and c[0] in ("core", "no_answer") else None
                if isinstance(n, str) and n not in names:
                    names.append(n)
        except Exception as e:
            print(f"cannot read {p}: {e}")

    sb = Sandbox(prefix="ui_record_")
    from core import games as G, installer, prefs
    from unittest.mock import patch
    gs = TP.make_games()
    rec = Recorder(gs)
    clock = time.time()
    inst = TP.Installer()
    sb._start(patch.object(installer, "install", inst.install))
    sb._start(patch.object(G, "quick_scan", lambda known, progress=None: (list(gs), [])))
    sb._start(patch.object(G, "scan_all", lambda progress=None: list(gs)))
    rec.install(names)
    rec.constants()
    TP.save_library(gs)
    prefs_now = json.loads(prefs.FILE.read_text(encoding="utf8")) if prefs.FILE.is_file() else {}

    # what the Rust window asked and the Python walk does not: ask Python
    # the same question before the walk changes anything (its own arguments, a "G:<name>" / {"name", "dir"}
    # game made the library's game), still in the sandbox
    have: set = set()
    by_name = {g.name: g for g in gs}

    def py_arg(v):
        if isinstance(v, str) and v.startswith("G:") and v[2:] in by_name:
            return by_name[v[2:]]
        if isinstance(v, dict) and "dir" in v and v.get("name") in by_name:
            return by_name[v["name"]]
        if isinstance(v, list):
            return [py_arg(x) for x in v]
        if isinstance(v, str) and len(v) > 2 and v[1:3] in (":\\", ":/"):
            return Path(v)            # Python's side takes paths as Path
        return v
    asked = 0
    for p in a.calls:
        try:
            calls = json.loads(Path(p).read_text(encoding="utf8"))
        except Exception:
            continue
        for c in calls:
            if not c or c[0] != "core" or c[1] in SKIP or c[1] in ACTIONS or c[1] in WRITES:
                continue
            args = [py_arg(x) for x in c[2:]]
            if all(k in have for k in rec.keys(c[1], args)):
                continue
            r = rec.resolve(c[1])
            if r is None:
                continue
            fn = getattr(r[0], r[1])
            fn = getattr(fn, "__wrapped__", fn)
            kw = args.pop() if args and isinstance(args[-1], dict) and "dir" not in args[-1] else {}
            if r[2] or isinstance(fn, type):
                continue
            try:
                v = fn(*args, **kw) if callable(fn) else fn
                rec.put(c[1], tuple(args), shaped(c[1], v, args, rec.conv, {}), 0)
            except (TypeError, AttributeError):
                continue            # the Rust arguments do not fit the Python signature: not an answer
            except Exception as e:
                rec.put(c[1], tuple(args), {"raise": type(e).__name__, "msg": str(e)}, 0)
            have.update(rec.keys(c[1], args))
            asked += 1
    if asked:
        print(f"asked Python {asked} questions only the Rust window made")

    steps = TP.read_script(a.script)
    w, h = (int(v) for v in a.size.split("x"))
    x, y = (int(v) for v in a.pos.replace("x", ",").split(","))
    app = TP.start_app(sb, a.scale, (w, h), (x, y), True)
    d = TP.Driver(sb, app, steps, out / "rec-captures", inst)
    rec.step = lambda: max(0, d.i - 1)
    d.snapshots = False
    # nobody captures here: every capture point is answered at once
    cap = out / "rec-captures"
    cap.mkdir(exist_ok=True)

    def answer_captures():
        if d.capture:
            (cap / f"{d.capture}.done").write_bytes(b"")
        if not d.done:
            app.root.after(150, answer_captures)
    app.root.after(300, answer_captures)
    TP.run(app.root, d)
    rec.constants()
    try:
        from core import library
        rec.put("library.FILE.is_file", (), bool(library.FILE.is_file()))
    except Exception:
        pass

    conv = Conv(gs)
    answers = first_answers(rec.records)
    fixture = {"games": [conv.game_fields(g) for g in gs], "prefs": prefs_now, "answers": answers, "clock": clock}
    (out / "fixture.json").write_text(json.dumps(fixture, indent=1), encoding="utf8")
    empty = dict(fixture, answers=dict(answers, **{"library.load": [None], "library.FILE.is_file": [False],
                                                    "lookout.set_games": [0], "lookout.count": [0]}))
    (out / "fixture-empty.json").write_text(json.dumps(empty, indent=1), encoding="utf8")
    (out / "rs-script.json").write_text(json.dumps(rs_script(steps, rec.records, gs, answers), indent=1),
                                        encoding="utf8")
    seen = sorted({k.split("@", 1)[0] for k in answers})
    info = {"recorded": seen, "unresolved": sorted(set(rec.unresolved)), "shape_failed": rec.failed,
            "never_called": sorted(set(n for n in names if n not in SKIP) - set(seen) - set(rec.unresolved)),
            "tk_failures": d.failures, "tk_errors": [e.splitlines()[-1] for e in sb.errors][:20]}
    (out / "record.json").write_text(json.dumps(info, indent=1), encoding="utf8")
    print(f"recorded {len(seen)} names, {len(rec.records)} answers -> {out / 'fixture.json'}")
    if info["unresolved"]:
        print("no Python function for:", ", ".join(info["unresolved"]))
    if d.failures:
        print("walk failures:", *d.failures, sep="\n  ")
    return 0


if __name__ == "__main__":
    code = main()
    sys.stdout.flush()
    os._exit(code)          # a worker the window started must not keep the process alive
