r"""core/autopilot.py against the port: plan / plan_reasons over shared
results, may_start and start (anti-cheat, a launcher, the game already
running, our own host64 helper, elevated with and without the machine's
layer list, the store's words, a refused launch - popen is recorded, never
run), names/summary, and run() end to end with the install, the wait and
the stop button scripted while the real start() and wait_closed() read a
scripted process table and clock. Nothing is launched or installed.
"""
from __future__ import annotations

import builtins
import json
import sys
from pathlib import Path

from core import autopilot as ap, child, installer, log, prefs, vulkan, wincrash

from . import watch as W
from .games import game_of
from .net import setup


def _att(a):
    return {"route": a.route, "installed": a.installed, "started": a.started, "ours": a.ours, "missing": a.missing,
            "elsewhere": a.elsewhere, "note": a.note, "why": a.why, "no_record": a.no_record, "loaded": a.loaded,
            "drawing": a.drawing}


def _out(o):
    return {"attempts": [_att(a) for a in o.attempts], "route": o.route, "ok": o.ok, "stopped": o.stopped,
            "installed": o.installed, "left": o.left, "note": o.note, "tried": o.tried, "summary": ap.summary(o)}


def _nth(v, i):
    return v[min(i, len(v) - 1)] if isinstance(v, list) and v else None


def _exc(cls, msg):
    k = getattr(installer, cls, None) or getattr(builtins, cls)
    return k(msg)


def _res(fn):
    try:
        return {"ok": fn()}
    except Exception as e:
        return {"err": type(e).__name__}


def py_answer(req: dict):
    setup(req)
    fake = W.Fake(req)
    if not isinstance(req.get("snaps"), list):
        fake.snaps = []
    record = Path(req["record"]) if req.get("record") else None
    if record is not None and record.is_file():
        record.unlink()
    if record is not None and req.get("record_hex"):
        record.write_bytes(bytes.fromhex(req["record_hex"]))
    logged, popens = [], []
    saved = (log.write, log.exception, ap.time, wincrash.elevated, vulkan.reaches_elevated, child.popen)

    def reaches(x64):
        v = req.get("reaches")
        if v == "raise":
            raise OSError("registry")
        return bool(v[1 if x64 else 0]) if isinstance(v, list) else False

    def popen(args, **kw):
        popens.append([str(args[0]), kw.get("cwd")] + [str(x) for x in args[1:]])
        e = req.get("popen_exc")
        if e:
            raise getattr(builtins, e[0])(e[1], e[2])

    log.write = lambda text, level="info": logged.append([level, text])
    log.exception = lambda where, exc=None: logged.append(
        ["ERROR", f"{where}\n{type(exc or sys.exc_info()[1]).__name__}"])
    wincrash.elevated = lambda: bool(req.get("elevated", False))
    vulkan.reaches_elevated = reaches
    child.popen = popen
    saved_worked = installer.WORKED
    if req.get("worked"):
        installer.WORKED = Path(req["worked"])
    saved_prefs = prefs.FILE
    prefs.FILE = Path(req.get("prefs") or "C:\\dlss5-rustdiff-no-prefs\\settings.json")
    prefs._good.clear()
    try:
        with W.patched(fake, record):
            ap.time = W._Clock(fake)
            g = game_of(req["game"]) if "game" in req else None
            data = json.loads(req["data"]) if isinstance(req.get("data"), str) else None
            op = req["op"]
            if op == "plan":
                kw = {"limit": req["limit"]} if "limit" in req else {}
                res = _res(lambda: ap.plan(req.get("first") or "", req.get("offer"), data, g,
                                           klass=req.get("klass") or "", driver=req.get("driver") or "", **kw))
            elif op == "plan_reasons":
                res = _res(lambda: [list(x) for x in ap.plan_reasons(req.get("offer") or [], data, g,
                                                                     req.get("klass") or "",
                                                                     req.get("driver") or "")])
            elif op == "may_start":
                res = _res(lambda: list(ap.may_start(g, check_running=req.get("check_running", False))))
            elif op == "start":
                res = _res(lambda: list(ap.start(g)))
            elif op == "names":
                res = _res(lambda: ap._names(req["paths"]))
            elif op == "vdf":
                def vj(n):
                    return [[k, vj(v) if isinstance(v, list) else v] for k, v in n]
                top = ap._vdf_read(bytes.fromhex(req["hex"]))
                res = {"ok": None if top is None else [vj(top), ap._vdf_write(top).hex()]}
            elif op == "steam_shortcut":
                vdf = Path(req["vdf"])
                ok, text = ap.steam_shortcut(vdf, g, req.get("running", False))
                bak = vdf.with_name(vdf.name + ap.SHORTCUTS_BACKUP)
                lc = vdf.with_name(ap.LOCALCONFIG)
                lb = lc.with_name(lc.name + ap.SHORTCUTS_BACKUP)
                res = {"ok": [ok, text, vdf.read_bytes().hex() if vdf.is_file() else None,
                              bak.read_bytes().hex() if bak.is_file() else None,
                              ap.launch_line(g), sorted(ap.playnite_action(g).items()),
                              lc.read_bytes().hex() if lc.is_file() else None,
                              lb.read_bytes().hex() if lb.is_file() else None]}
            elif op == "probe_verdict":
                def pv():
                    a = ap.probe_verdict(g)
                    w = installer.WORKED
                    rec = json.loads(w.read_text(encoding="utf8")) if w.is_file() else None
                    return [list(a) if a else None,
                            [[v.get("source"), v.get("versions")] for v in rec.values()] if rec else None]
                res = _res(pv)
            elif op == "run":
                logs, installs, waits = [], [], []
                cnt = {"stop": 0, "close": 0, "start": 0}
                probed = []

                def probe(folder, since):
                    i = len(probed)
                    probed.append(since)
                    v = _nth(req.get("probes"), i)
                    if v == "raise":
                        raise OSError("probe")
                    return v

                def install(game, opt):
                    i = len(installs)
                    installs.append([opt.path, opt.opti_proxy])
                    step = _nth(req.get("installs"), i) or {}
                    man = Path(game.install_dir) / "dlss5-autopilot.json"
                    if isinstance(step.get("record"), str):
                        man.write_text(step["record"], encoding="utf8", newline="")
                    elif step.get("record") is False:
                        man.unlink(missing_ok=True)
                    if step.get("exc"):
                        raise _exc(*step["exc"])
                    rep = installer.Report()
                    rep.warnings = list(step.get("warnings") or [])
                    return rep

                def options(opt, route):
                    if req.get("options_exc") == route:
                        raise ValueError("bad options")
                    from dataclasses import replace
                    return replace(opt, path=route)

                def wait(root, ours, exe, seconds=0, tick=None):
                    i = len(waits)
                    waits.append([str(root), ours, exe, float(seconds)])
                    step = _nth(req.get("waits"), i) or {}
                    for _ in range(step.get("ticks", 0)):
                        if not tick(0, None):
                            return []
                    return [W._sighting(x) for x in step.get("seen") or []]

                def stop():
                    i = cnt["stop"]
                    cnt["stop"] += 1
                    return bool(_nth(req.get("stops"), i))

                def start(game):
                    i = cnt["start"]
                    cnt["start"] += 1
                    s = _nth(req["starts"], i)
                    return bool(s[0]), s[1]

                def closed(folder, exe, hooks):
                    i = cnt["close"]
                    cnt["close"] += 1
                    return bool(_nth(req["closes"], i))

                def closed_real(folder, exe, hooks):
                    cnt["close"] += 1
                    return ap.wait_closed(folder, exe, hooks)

                hooks = ap.Hooks(install=install, wait=wait, log=lambda t, k="": logs.append([t, k]), stop=stop,
                                 seconds=req.get("seconds", ap.START_SECONDS), options=options,
                                 start=start if isinstance(req.get("starts"), list) else None,
                                 closed=closed if isinstance(req.get("closes"), list) else closed_real,
                                 probe=probe if isinstance(req.get("probes"), list) else None,
                                 probe_seconds=req.get("probe_seconds", ap.PROBE_SECONDS))
                out = _res(lambda: _out(ap.run(g, installer.Options(), req["routes"], hooks)))
                wf = installer.WORKED
                try:
                    rec = json.loads(wf.read_text(encoding="utf8")) if wf.is_file() else None
                except ValueError:
                    rec = None
                worked = ([[v.get("source"), v.get("versions"), v.get("path")] for v in rec.values()]
                          if isinstance(rec, dict) else None)
                res = {"ok": {"out": out, "hooks": logs, "installs": installs, "waits": waits,
                              "stops": cnt["stop"], "closes": cnt["close"], "probed": probed,
                              "worked": worked}}
            else:
                raise KeyError(op)
    finally:
        (log.write, log.exception, ap.time, wincrash.elevated, vulkan.reaches_elevated, child.popen) = saved
        prefs.FILE = saved_prefs
        installer.WORKED = saved_worked
        prefs._good.clear()
    res["log"] = logged
    res["popens"] = popens
    res["sleeps"] = fake.sleeps
    res["procs_calls"] = fake.calls
    res["record"] = record.read_bytes().decode("utf8", "replace") if record is not None and record.is_file() else None
    return res


# ------------------------------------------------------------------ fixtures

def _sight(path, ours=(), elsewhere=(), missing=(), name="Game.exe", pid=100):
    return {"proc": [pid, 4, name, path], "loaded": [pid, path, [path] + list(ours), ""], "ours": list(ours),
            "elsewhere": list(elsewhere), "missing": list(missing), "graphics": ["d3d11.dll"]}


def requests(base: Path, games: list[Path]):
    n = 0

    def d():
        nonlocal n
        n += 1
        return str(base / f"r{n}")

    data = {"games": {"game.exe": {"routes": {"feeder": {"worked": 3, "failed": 0}, "renodx": {"worked": 0, "failed": 4},
                                              "native": {"worked": 1, "failed": 1}}}},
            "totals": {"routes": {"optiscaler": {"worked": 9, "failed": 1}}}}
    # 616.64: the feeder 4 of 18 there, 103 of 197 everywhere - drops below bridge
    bad = {"games": {"a.exe": {"routes": {"feeder": {"worked": 103, "failed": 94}}},
                     "b.exe": {"routes": {"bridge": {"worked": 3, "failed": 2}}}},
           "by_driver": {"616.64": {"feeder": {"worked": 4, "failed": 14}}, "621.40": {"feeder": {"worked": 10}}}}
    datas = [None, json.dumps(data), json.dumps({}), json.dumps({"games": 5}), json.dumps([1]),
             json.dumps({"games": {"game.exe": {"routes": {"bridge": {"worked": "x"}}}}}), json.dumps(bad)]
    drivers = ["", "616.64", "621.40", "garbage"]
    offers = [None, [], ["renodx", "feeder", "native", "uplift"], ["uplift"], ["optiscaler", "bridge", "renodx"],
              ["feeder", "feeder", "renodx"], ["feeder", "bridge", "renodx"], ["amd"],
              ["feeder", "amd", "renodx"]]
    gm = {"name": "G", "folder": str(base / "pg"), "exe": str(base / "pg" / "Game.exe")}
    for first in ("", "renodx", "uplift", "remix", "feeder", "amd"):
        for offer in offers:
            for dt in datas:
                for game in (gm, None):
                    for limit in (None, 0, -2, 1, 5):
                        if limit not in (None, 1) and (dt != datas[1] or game is None):
                            continue
                        r = {"op": "plan", "first": first, "offer": offer, "data": dt}
                        if dt == datas[-1]:
                            for drv in drivers if limit is None else ():
                                yield dict(r, driver=drv, **({"game": game} if game else {}))
                            continue
                        if game is not None:
                            r["game"] = game
                        if limit is not None:
                            r["limit"] = limit
                        yield r
    for offer in offers[1:]:
        for dt in datas:
            for game in (gm, None):
                r = {"op": "plan_reasons", "offer": offer, "data": dt, "klass": ""}
                if game is not None:
                    r["game"] = game
                for drv in drivers:
                    yield dict(r, driver=drv)
    for paths in ([], ["C:/a/dxgi.dll"], ["C:\\a\\dxgi.dll", "D:/b/DXGI.dll", "x/dxgi.dll"],
                  ["a/4.dll", "b/3.dll", "c/2.dll", "d/1.dll", "e/\u00e9.dll", "e/\u00e9.dll"], ["noslash.dll", ""]):
        yield {"op": "names", "paths": paths}

    # ---- may_start / start
    def folder(dd, files=()):
        out = [{"path": "g/Game.exe", "text": "x"}]
        out += [{"path": f, "text": "x"} for f in files]
        return out

    vk = json.dumps({"path": "renodx", "proxy": "(vulkan layer)", "files": ["ReShade64.dll"], "exe": "Game.exe"})
    for name, files, gkw, kw in [
        ("plain", [], {}, {}),
        ("no-exe", [], {"exe": None}, {}),
        ("anticheat", ["g/EasyAntiCheat/EasyAntiCheat_x64.dll", "g/BEService.exe"], {}, {}),
        ("launcher", [], {"exe": "g/Launcher.exe"}, {}),
        ("steam", [], {"source": "Steam"}, {}),
        ("emulator", [], {"source": "Emulator"}, {}),
        ("manual-upper", [], {"source": "MANUAL"}, {}),
        ("source-int", [], {"source": 5}, {}),
        ("source-none", [], {"source": None}, {}),
        ("elevated-vk", [], {"bitness": 64}, {"elevated": True, "record": vk}),
        ("elevated-vk-reach", [], {"bitness": 64}, {"elevated": True, "record": vk, "reaches": [False, True]}),
        ("elevated-vk-32", [], {"bitness": 32}, {"elevated": True, "record": vk, "reaches": [True, False]}),
        ("elevated-vk-raise", [], {"bitness": 64}, {"elevated": True, "record": vk, "reaches": "raise"}),
        ("elevated-vk-nobits", [], {"bitness": None}, {"elevated": True, "record": vk, "reaches": [True, True]}),
        ("elevated-vk-float", [], {"bitness": 64.0}, {"elevated": True, "record": vk, "reaches": [False, True]}),
        ("elevated-dxgi", [], {"bitness": 64}, {"elevated": True,
                                               "record": json.dumps({"proxy": "dxgi.dll"})}),
        ("not-elevated-vk", [], {"bitness": 64}, {"record": vk}),
        ("elevated-badrec", [], {"bitness": 64}, {"elevated": True, "record": "[1]"}),
    ]:
        for check in (False, True):
            for snap in ("none", "game", "helper", "child", "other-exe"):
                if not check and snap != "none":
                    continue
                dd = d()
                g = {"name": "G", "folder": dd + "\\g", "exe": dd + "\\g\\Game.exe", "source": "Manual", **gkw}
                if isinstance(gkw.get("exe"), str):
                    g["exe"] = dd + "\\" + gkw["exe"].replace("/", "\\")
                st = folder(dd, files)
                if "record" in kw:
                    st.append({"path": "g/dlss5-autopilot.json", "text": kw["record"]})
                snaps = {"none": [[]],
                         "game": [[[100, 4, "Game.exe", dd + "\\g\\Game.exe"]]],
                         "helper": [[[101, 4, "dlss5-feed-host64.exe", dd + "\\g\\host64\\dlss5-feed-host64.exe"]]],
                         "child": [[[100, 4, "Launcher.exe", dd + "\\g\\Launcher.exe"],
                                    [102, 100, "Game-Win64-Shipping.exe", "C:\\Elsewhere\\Game-Win64-Shipping.exe"]]],
                         "other-exe": [[[103, 4, "CrashReporter.exe", dd + "\\g\\CrashReporter.exe"]]]}[snap]
                r = {"op": "may_start", "dir": dd, "game": g, "setup": st, "check_running": check, "snaps": snaps,
                     **{k: v for k, v in kw.items() if k != "record"}}
                yield r
                yield dict(r, op="start")
                yield dict(r, op="start", popen_exc=["FileNotFoundError", 2, "No such file"])

    # ---- run, end to end
    def R(route, files=("dxgi.dll", "ReShade.ini"), **extra):
        return json.dumps({"path": route, "files": list(files), "exe": "Game.exe", **extra})

    RB = "rolled back: nothing of this install was left in the folder"
    LOST = installer.RECORD_LOST_HEAD + "the record could not be written: remove dxgi.dll by hand."
    ROLL = ("Nothing of it was left in the folder.\n\nWindows refused to write dxgi.dll:\n  it is in use"
            " by another process\n\nmore")
    scen = []

    def S(name, routes, **kw):
        scen.append((name, routes, kw))

    G3 = ["renodx", "feeder", "native"]
    S("loaded-first", G3, installs=[{"record": R("renodx")}], waits=[{"ticks": 2, "seen": ["OURS"]}])
    S("loaded-second", G3, installs=[{"record": R("renodx")}, {"record": R("feeder")}],
      waits=[{"seen": ["NONE"]}, {"seen": ["OURS", "HELPER", "OTHER", "OTHER2", "OTHER3"]}],
      snaps=[[], []])
    S("elsewhere-all", G3 + ["bridge"], installs=[{"record": R(r)} for r in G3], waits=[{"seen": ["ELSE"]}],
      snaps=[[]])
    S("elsewhere-and-ours", G3, installs=[{"record": R("renodx")}], waits=[{"seen": ["BOTH"]}], snaps=[[]])
    S("close-waits", G3, installs=[{"record": R("renodx")}], waits=[{"seen": ["NONE"]}],
      snaps="UP5")
    S("close-never", G3, installs=[{"record": R("renodx")}], waits=[{"seen": ["NONE"]}], snaps="UPALL")
    S("close-stop", G3, installs=[{"record": R("renodx")}], waits=[{"seen": ["NONE"]}], snaps="UPALL",
      stops=[False, False, False, True])
    S("never-seen", G3, installs=[{"record": R("renodx")}], waits=[{"ticks": 3, "seen": []}])
    S("never-seen-stop", G3, installs=[{"record": R("renodx")}], waits=[{"ticks": 3, "seen": ["OURS"]}],
      stops=[False, False, True])
    S("stop-first", G3, stops=[True])
    S("record-lost", G3, installs=[{"record": False, "warnings": ["other", LOST]}])
    S("install-fails", G3, installs=[{"exc": ["InstallError", "the add-on did not download"]}])
    S("install-fails-all", G3, installs=[{"exc": ["InstallError", "x"]}, {"exc": ["RuntimeError", ""]},
                                         {"exc": ["InstallError", "  \n  "]}])
    S("install-locked", G3, installs=[{"exc": ["InstallError", ROLL]}, {"record": R("feeder")}],
      waits=[{"seen": ["OURS"]}], closes=[True])
    S("install-locked-noclose", G3, installs=[{"exc": ["PermissionError", "Windows refused to write dxgi.dll"]}],
      closes=[False])
    S("install-locked-noclose-stop", G3, installs=[{"exc": ["InstallError", "Game.exe is running"]}],
      closes=[False], stops=[False, True])
    S("install-locked-real", G3, installs=[{"exc": ["InstallError", "Game.exe is running"]}, {"record": R("feeder")}],
      waits=[{"seen": ["OURS"]}], snaps="UP5")
    S("install-locked-last", ["renodx"], installs=[{"exc": ["InstallError", "Game.exe is running"]}])
    S("options-raise", G3, options_exc="renodx", installs=[{"record": R("feeder")}], waits=[{"seen": ["OURS"]}])
    S("started-scripted", G3, installs=[{"record": R("renodx")}], waits=[{"seen": []}],
      starts=[[False, "Steam game: start it there"]])
    S("started-scripted-quiet", G3, installs=[{"record": R("renodx")}], waits=[{"seen": []}], starts=[[False, ""]])
    S("started-true", G3, installs=[{"record": R("renodx")}], waits=[{"seen": ["OURS"]}], starts=[[True, "x"]])
    S("rolled-left", G3, installs=[{"record": json.dumps({"notes": [RB], "path": "renodx"}),
                                    "exc": ["InstallError", "x"]}])
    S("left-record", G3, installs=[{"exc": ["InstallError", "x"]}], pre=R("bridge"))
    S("left-record-notes-str", G3, installs=[{"exc": ["InstallError", "x"]}],
      pre=json.dumps({"path": "bridge", "notes": "zz " + RB}))
    S("left-record-notes-int", G3, installs=[{"exc": ["InstallError", "x"]}], pre=json.dumps({"path": 5, "notes": 5}))
    S("record-list", G3, installs=[{"record": "[1]"}], waits=[{"seen": ["OURS"]}])
    S("record-files-str", G3, installs=[{"record": json.dumps({"files": "ab", "exe": 7})}],
      waits=[{"seen": ["OURS"]}])
    S("record-broken", G3, installs=[{"record": "{x"}], waits=[{"seen": ["NONE"]}], closes=[True, True])
    S("remember-fails", G3, installs=[{"record": R("renodx")}], waits=[{"seen": ["OURS"]}], record_hex=json.dumps(
        {f"k{i}": {"at": i} for i in range(41)} | {"bad": 5}).encode().hex())
    # the in-game probe after a sighting: drawing, never drawing, the feed
    # never ran, a probe that raises or says nothing, a route without it
    PR = ("dxgi.dll", "dlss5-probe.addon64")
    DRAW = {"started_utc": "2099-01-01T00:00:00Z", "presents": 9, "effect_frames": 9,
            "techniques_enabled": ["DLSS5_Feed.fx"]}
    S("probe-drawing", G3, installs=[{"record": R("renodx", PR)}], waits=[{"seen": ["OURS"]}],
      probes=[None, {"presents": 0}, DRAW])
    S("probe-no-frames", G3, installs=[{"record": R("renodx", PR)}, {"record": R("feeder", PR)}],
      waits=[{"seen": ["OURS"]}], probes=[{"presents": 0}], snaps=[[]], closes=[True, True])
    S("probe-no-feed", ["feeder", "native"], installs=[{"record": R("feeder", PR)}, {"record": R("native", PR)}],
      waits=[{"seen": ["OURS"]}], probes=[{"presents": 5, "effect_frames": 0}, DRAW], closes=[True])
    S("probe-silent", G3, installs=[{"record": R("renodx", PR)}], waits=[{"seen": ["OURS"]}],
      probes=["raise", None, {}, 5, {"presents": None}, {"presents": "x"}])
    S("probe-stop", G3, installs=[{"record": R("renodx", PR)}], waits=[{"seen": ["OURS"]}],
      probes=[{"presents": 0}], stops=[False, False, True])
    S("probe-not-ours", G3, installs=[{"record": R("renodx")}], waits=[{"seen": ["OURS"]}],
      probes=[{"presents": 0}])
    S("probe-sub", G3, installs=[{"record": R("renodx", ("dxgi.dll", "x\\DLSS5-PROBE.ADDON32"))}],
      waits=[{"seen": ["OURS"]}], probes=[{"presents": 0}], probe_seconds=0.0)
    # pending is not missing (3.0 gate): a heartbeat still at presents 0, or
    # the feed not run while the effects compile, is unknown at the end of
    # the window; the game's own shutdown (pid 100) or 120 frames after the
    # effects loaded decide. A drawn complete install is remembered.
    COMP = dict(complete=True, components={"reshade": "6.4.1", "renodx": "own:x"})
    S("probe-slow-start", G3, installs=[{"record": R("renodx", PR)}], waits=[{"seen": ["OURS"]}],
      probes=[{"presents": 0, "pid": 100}])
    S("probe-own-exit", G3, installs=[{"record": R("renodx", PR)}, {"record": R("feeder", PR)}],
      waits=[{"seen": ["OURS"]}], probes=[{"presents": 0}, {"presents": 0, "reason": "shutdown", "pid": 100}],
      closes=[True, True])
    S("probe-other-exit", G3, installs=[{"record": R("renodx", PR)}],
      waits=[{"seen": ["OURS"]}], probes=[{"presents": 0, "reason": "shutdown", "pid": 7}])
    S("probe-exit-pid-odd", G3, installs=[{"record": R("renodx", PR)}], waits=[{"seen": ["OURS"]}],
      probes=[{"presents": 0, "reason": "shutdown", "pid": 100.0}, {"presents": 0, "reason": "shutdown",
                                                                      "pid": True}])
    S("probe-compiling", ["feeder", "native"], installs=[{"record": R("feeder", PR)}],
      waits=[{"seen": ["OURS"]}], probes=[{"presents": 900, "effect_frames": 0, "techniques_total": 0}])
    S("probe-no-feed-loaded", ["feeder", "native"],
      installs=[{"record": R("feeder", PR)}, {"record": R("native", PR)}], waits=[{"seen": ["OURS"]}],
      probes=[{"presents": 5, "effect_frames": 0, "techniques_total": 3},
              {"presents": 125, "effect_frames": 0, "techniques_total": 3, "techniques_enabled": ["x.fx:y"]}],
      closes=[True])
    S("probe-no-feed-short", ["feeder", "native"], installs=[{"record": R("feeder", PR)}],
      waits=[{"seen": ["OURS"]}],
      probes=[{"presents": 5, "effect_frames": 0, "techniques_total": 3},
              {"presents": 124, "effect_frames": 0, "techniques_total": 3}])
    S("probe-no-feed-odd", ["feeder", "native"], installs=[{"record": R("feeder", PR)}],
      waits=[{"seen": ["OURS"]}],
      probes=[{"presents": 5, "effect_frames": 0, "techniques_total": True},
              {"presents": -9, "effect_frames": 0, "techniques_total": 3}])
    S("probe-drawn-remembered", G3, installs=[{"record": R("renodx", PR, **COMP)}], waits=[{"seen": ["OURS"]}],
      probes=[{"presents": 0}, DRAW])
    S("probe-loaded-not-remembered", G3, installs=[{"record": R("renodx", PR, **COMP)}],
      waits=[{"seen": ["OURS"]}], probes=[{"presents": 0}])
    S("empty", [])
    S("four", ["a", "b", "c", "d"], installs=[{"exc": ["InstallError", "x"]}])
    for name, routes, kw in scen:
        for start_real in (False, True):
            dd = d()
            exe = dd + "\\g\\Game.exe"
            sights = {"OURS": _sight(exe, ours=[dd + "\\g\\dxgi.dll"]),
                      "NONE": _sight(exe, missing=["dxgi.dll"]),
                      "ELSE": _sight(exe, elsewhere=["C:\\Windows\\System32\\dxgi.dll"], missing=["dxgi.dll"]),
                      "BOTH": _sight(exe, ours=[dd + "\\g\\dxgi.dll"], elsewhere=["C:\\Windows\\System32\\dxgi.dll"]),
                      "HELPER": _sight(dd + "\\g\\host64\\dlss5-feed-host64.exe", name="dlss5-feed-host64.exe",
                                       pid=101),
                      "OTHER": _sight(dd + "\\g\\a.exe", name="a.exe", pid=102),
                      "OTHER2": _sight(dd + "\\g\\b.exe", name="b.exe", pid=103),
                      "OTHER3": _sight(dd + "\\g\\c.exe", name="c.exe", pid=104)}
            up = [[100, 4, "Game.exe", exe]]
            snaps = kw.get("snaps")
            if snaps == "UP5":
                snaps = [[]] + [up] * 5 + [[]]
            elif snaps == "UPALL":
                snaps = [[]] + [up]
            waits = [dict(w, seen=[sights[s] for s in w.get("seen", [])]) for w in kw.get("waits", [])]
            st = [{"path": "g/Game.exe", "text": "x"}]
            if kw.get("pre"):
                st.append({"path": "g/dlss5-autopilot.json", "text": kw["pre"]})
            r = {"op": "run", "dir": dd, "routes": routes, "setup": st, "record": dd + "\\sightings.json",
                 "game": {"name": "G", "folder": dd + "\\g", "exe": exe, "source": "Steam", "bitness": 64},
                 "installs": kw.get("installs", []), "waits": waits, "stops": kw.get("stops", [False]),
                 "seconds": 120.0, "worked": dd + "\\worked.json"}
            if snaps is not None:
                r["snaps"] = snaps
            if "closes" in kw:
                r["closes"] = kw["closes"]
            if "starts" in kw and not start_real:
                r["starts"] = kw["starts"]
            elif not start_real:
                r["starts"] = [[True, ""]]
            if "options_exc" in kw:
                r["options_exc"] = kw["options_exc"]
            if "record_hex" in kw:
                r["record_hex"] = kw["record_hex"]
            if "probes" in kw:
                r["probes"] = kw["probes"]
                r["probe_seconds"] = kw.get("probe_seconds", 3.0)
            yield r

    # ---- start with the game's own launch arguments (prefs.launch_args)
    for text in ("-dx12 -novid", 'a "b c" d', 'x\\"y \\\\"q r"', "  ", 'C:\\a\\b ""', "\u0130 \u3000x"):
        for spell in ("same", "upper", "other"):
            dd = d()
            key = {"same": dd + "\\g", "upper": (dd + "\\G\\").upper(), "other": dd + "\\h"}[spell]
            pf = {"launch_args": {key.lower().rstrip("\\"): text}}
            g = {"name": "G", "folder": dd + "\\g", "exe": dd + "\\g\\Game.exe", "source": "Manual"}
            yield {"op": "start", "dir": dd, "game": g, "prefs": dd + "\\settings.json",
                   "setup": [{"path": "g/Game.exe", "text": "x"},
                             {"path": "settings.json", "text": json.dumps(pf)}], "snaps": [[]]}

    # ---- Steam's binary shortcut list: read/write, then the helper
    def vb(nodes):
        out = b""
        for k, v in nodes:
            kb = k.encode() + b"\0"
            if isinstance(v, list):
                out += b"\x00" + kb + vb(v)
            elif isinstance(v, int):
                out += b"\x02" + kb + (v & 0xFFFFFFFF).to_bytes(4, "little")
            else:
                out += b"\x01" + kb + v.encode() + b"\0"
        return out + b"\x08"
    good = vb([("shortcuts", [("0", [("appid", -5), ("AppName", "Other"), ("Exe", '"C:\\x\\o.exe"'),
                                       ("tags", [("0", "fav")])])])])
    for h in (good, b"", b"\x08", b"\x08\x08", good[:-1], good + b"\x00", b"\x01a\x00b", b"\x02a\x00\x01\x02",
              b"\x05a\x00\x08", b"\x01a\x00\xff\x00\x08", b"\x00a\x00" * 40 + b"\x08" * 41,
              b"\x00a\x00" * 20 + b"\x08" * 21, b"\x01\x00\x00\x08", b"\x02k\x00\xff\xff\xff\xff\x08"):
        yield {"op": "vdf", "hex": h.hex()}
    for case in ("none", "good", "mine", "mine-noopt", "bad", "other-top", "num-keys", "big-key"):
        for running in (False, True):
            for args in ("-dx12", ""):
                dd = d()
                exe = dd + "\\g\\Game.exe"
                st = [{"path": "g/Game.exe", "text": "x"}]
                if args:
                    st.append({"path": "settings.json", "text": json.dumps(
                        {"launch_args": {(dd + "\\g").lower(): args}})})
                mine = [("appid", 1), ("Exe", ' "' + exe.upper() + '" '), ("LaunchOptions", "old")]
                body = {"good": vb([("shortcuts", [("0", [("Exe", '"C:\\x.exe"')])])]),
                        "mine": vb([("shortcuts", [("0", mine), ("1", mine)])]),
                        "mine-noopt": vb([("shortcuts", [("0", mine[:2])])]),
                        "bad": b"\x00shortcuts\x00\x01",
                        "other-top": vb([("Shortcuts", "x")]),
                        "num-keys": vb([("shortcuts", [("3", []), ("x", []), ("12", 5)])]),
                        "big-key": vb([("shortcuts", [("99999999999", [])])])}.get(case)
                if body is not None:
                    st.append({"path": "cfg/shortcuts.vdf", "hex": body.hex()})
                yield {"op": "steam_shortcut", "dir": dd, "setup": st, "vdf": dd + "\\cfg\\shortcuts.vdf",
                       "running": running, "prefs": dd + "\\settings.json",
                       "game": {"name": "G" if case != "good" else "", "folder": dd + "\\g", "exe": exe,
                                "source": "Manual"}}
    yield {"op": "steam_shortcut", "vdf": "C:\\nope\\s.vdf", "game": {"name": "G", "folder": "C:\\nope", "exe": None}}

    # ---- a game Steam owns: its own entry in localconfig.vdf (3.0 gate),
    # changed in place or left alone, never a second non-Steam shortcut
    def lc(app_body, nl="\n", extra=""):
        t = ('"UserLocalConfigStore"\n{\n\t"Software"\n\t{\n\t\t"valve"\n\t\t{\n\t\t\t"Steam"\n\t\t\t{\n'
             '\t\t\t\t"Apps"\n\t\t\t\t{\n\t\t\t\t\t"10"\n\t\t\t\t\t{\n\t\t\t\t\t\t"LastPlayed"\t\t"1"\n'
             '\t\t\t\t\t}\n' + app_body + '\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n'
             '\t"friends"\n\t{\n\t\t"p"\t\t"C:\\\\a \\"q\\" \u00e9"\n\t}\n' + extra + '}\n')
        return t.replace("\n", nl)
    APP = '\t\t\t\t\t"440"\n\t\t\t\t\t{\n\t\t\t\t\t\t"LastPlayed"\t\t"2"\n{lo}\t\t\t\t\t}\n'
    LCS = {"none": None,
           "noopt": lc(APP.replace("{lo}", "")),
           "old": lc(APP.replace("{lo}", '\t\t\t\t\t\t"launchoptions"\t\t"-old \\"x\\" C:\\\\y"\n')),
           "same": lc(APP.replace("{lo}", '\t\t\t\t\t\t"LaunchOptions"\t\t"-dx12 \\"a b\\" C:\\\\z"\n')),
           "crlf": lc(APP.replace("{lo}", ""), "\r\n"),
           "no-app": lc(""),
           "no-apps": lc("").replace('"Apps"', '"Other"'),
           "two-apps": lc(APP.replace("{lo}", "") * 2),
           "two-opts": lc(APP.replace("{lo}", '\t\t\t\t\t\t"LaunchOptions"\t\t"a"\n\t\t\t\t\t\t"LAUNCHOPTIONS"\t\t"b"\n')),
           "opt-block": lc(APP.replace("{lo}", '\t\t\t\t\t\t"LaunchOptions"\n\t\t\t\t\t\t{\n\t\t\t\t\t\t}\n')),
           "app-string": lc('\t\t\t\t\t"440"\t\t"x"\n'),
           "one-line": lc('\t\t\t\t\t"440"\t{ "LastPlayed" "2" }\n'),
           "two-tops": lc(APP.replace("{lo}", "")) + '"x"\t"y"\n',
           "unquoted": lc(APP.replace("{lo}", "")).replace('"LastPlayed"\t\t"2"', 'LastPlayed\t\t"2"'),
           "include": "#include \"x.vdf\"\n" + lc(APP.replace("{lo}", "")),
           "cond": lc(APP.replace("{lo}", "")).replace('"2"', '"2" [$WIN32]'),
           "comment": "// c\n" + lc(APP.replace("{lo}", ""), extra='\t// "x" {\n'),
           "brace-in-str": lc(APP.replace("{lo}", '\t\t\t\t\t\t"LaunchOptions"\t\t"{ } \\\\"\n')),
           "unterminated": lc(APP.replace("{lo}", ""))[:-30] + '"abc',
           "esc-end": '"UserLocalConfigStore" { "a" "b\\',
           "unbalanced": lc(APP.replace("{lo}", "")) + "}",
           "short": lc(APP.replace("{lo}", ""))[:-3],
           "value-top": '"UserLocalConfigStore"\t"x"\n',
           "deep": '"UserLocalConfigStore"\n' + "{\"k\"\n" * 40 + "}" * 40 + "\n",
           "empty": "", "bom": "\ufeff" + lc(APP.replace("{lo}", "")),
           "other-case": lc(APP.replace("{lo}", "")).replace('"Software"', '"SOFTWARE"').replace(
               '"UserLocalConfigStore"', '"userlocalconfigstore"'),
           "kelvin": lc(APP.replace("{lo}", "")).replace('"Steam"', '"\u212asteam"')}
    for case, text in LCS.items():
        for running in (False, True) if case in ("noopt", "none") else (False,):
            for args in ('-dx12 "a b" C:\\z', "") if case in ("noopt", "old", "same") else ('-dx12 "a b" C:\\z',):
                for bak in (False, True) if case == "old" else (False,):
                    dd = d()
                    gd = dd + "\\lib\\steamapps\\common\\G"
                    st = [{"path": "lib/steamapps/common/G/Game.exe", "text": "x"},
                          {"path": "lib/steamapps/appmanifest_440.acf",
                           "text": '"AppState"\n{\n\t"appid"\t\t"440"\n\t"installdir"\t\t"g"\n}\n'}]
                    if args:
                        st.append({"path": "settings.json", "text": json.dumps({"launch_args": {gd.lower(): args}})})
                    if text is not None:
                        st.append({"path": "cfg/localconfig.vdf",
                                   "hex": (text.encode("utf-8") if case != "bad-utf8" else b"\xff").hex()})
                    if bak:
                        st.append({"path": "cfg/localconfig.vdf" + ".dlss5-autopilot-backup", "text": "first"})
                    yield {"op": "steam_shortcut", "dir": dd, "setup": st, "vdf": dd + "\\cfg\\shortcuts.vdf",
                           "running": running, "prefs": dd + "\\settings.json",
                           "game": {"name": "G", "folder": gd, "exe": gd + "\\Game.exe", "source": "Steam"}}
    dd = d()
    yield {"op": "steam_shortcut", "dir": dd, "vdf": dd + "\\cfg\\shortcuts.vdf", "prefs": dd + "\\settings.json",
           "setup": [{"path": "lib/steamapps/common/G/Game.exe", "text": "x"},
                     {"path": "lib/steamapps/appmanifest_440.acf", "text": '"appid" "440" "installdir" "G"'},
                     {"path": "settings.json", "text": json.dumps(
                         {"launch_args": {(dd + "\\lib\\steamapps\\common\\G").lower(): "-a"}})},
                     {"path": "cfg/localconfig.vdf", "hex": "ff22"}],
           "game": {"name": "G", "folder": dd + "\\lib\\steamapps\\common\\G",
                    "exe": dd + "\\lib\\steamapps\\common\\G\\Game.exe", "source": "Steam"}}

    # ---- probe_verdict: the person's own answer in the overlay
    for man in (True, False):
        for hb in ({"user_verdict": "works", "user_note": "ok"}, {"user_verdict": "not_working", "user_note": 5},
                   {"user_verdict": "maybe"}, {}, None, {"user_verdict": "works", "started_utc": "2001-01-01T00:00:00Z"}):
            dd = d()
            st = [{"path": "g/Game.exe", "text": "x"}]
            if man:
                st.append({"path": "g/dlss5-autopilot.json", "text": json.dumps(
                    {"path": "feeder", "complete": True, "components": {"reshade": "6.9.0"}})})
            if hb is not None:
                st.append({"path": "g/dlss5-probe.json", "text": json.dumps(
                    {"probe": "dlss5-probe", "started_utc": "2099-01-01T00:00:00Z", "presents": 1,
                     "user_verdict_utc": "2099-01-01T00:01:00Z"} | hb)})
            yield {"op": "probe_verdict", "dir": dd, "setup": st, "worked": dd + "\\worked.json",
                   "game": {"name": "G", "folder": dd + "\\g", "exe": dd + "\\g\\Game.exe", "source": "Manual"}}

    # ---- this machine's games, read only: anti-cheat, the record, the store's words
    for gd in games:
        for src in ("Steam", "Manual"):
            yield {"op": "may_start", "game": {"name": gd.name, "folder": str(gd), "exe": str(gd / "Game.exe"),
                                              "source": src, "bitness": 64}, "elevated": True, "reaches": [False, False]}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
# autopilot-record: _files() reads a record that is not a dict as none and
# keeps only a list's text entries.
def _fixed_files(root):
    man = installer._previous_manifest(root) or {}
    man = man if isinstance(man, dict) else {}
    files = man.get("files")
    files = [f for f in files if isinstance(f, str)] if isinstance(files, list) else []
    return files, str(man.get("exe") or "")


def py_fixed(req):
    """autopilot-record, plus worker C's watch-at twin (watch.remember past
    40 sightings), since run() records through the port's watch crate."""
    from core import watch as cw
    old = ap._files, cw.remember, cw.last_sighting
    ap._files = _fixed_files
    try:
        mine = py_answer(req)
        cw.remember = getattr(W, "_remember_fixed", cw.remember)
        cw.last_sighting = getattr(W, "_last_sighting_fixed", cw.last_sighting)
        both = py_answer(req)
    finally:
        ap._files, cw.remember, cw.last_sighting = old
    return {"id": "autopilot-record" if both == mine else "watch-at", "ans": both}
