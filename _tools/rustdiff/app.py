r"""dlss5_autopilot.py (the entry: command line and window start) against
rust/crates/app (probe-app).

A question is an argv. The answer is stdout, stderr, the exit code (or the
class of what escaped main), and the machine calls made, in order, with
their arguments.

Two modes. "stub": every machine call is a RECORDED STUB answered from the
request (a list per call, front first, the last one sticky; {"raise": cls}
raises). "real": the read-only calls go to the real modules / the ported
crates with LOCALAPPDATA in a scratch folder - this machine's game folders
are read through them with --check - and every writer (install,
uninstall, the Vulkan clean-up, the own-fg store, the video player, the
window) is still a stub. Nothing is installed, launched or fetched.
"""
from __future__ import annotations

import contextlib
import copy
import io
import os
import sys
import types
from pathlib import Path

from core import community, dlss, games, gpu, installer, net, optiscaler, ownfg, prefs, reshade_ini  # noqa: F401
from core import clip, mirror, sources, video, vulkan

from . import ROOT, make_pe, touch

if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
import dlss5_autopilot as A  # noqa: E402

R = None


class Run:
    def __init__(self, req):
        self.real = req.get("mode") == "real"
        self.answers = copy.deepcopy(req.get("answers") or {})
        self.calls = []
        self.depth = 0


def exc(cls, msg):
    import builtins
    known = {"InstallError": installer.InstallError, "OwnFgError": ownfg.OwnFgError,
             "MirrorError": mirror.MirrorError, "ClipError": clip.ClipError}
    return (known.get(cls) or getattr(builtins, cls))(msg)


def ans(key):
    q = R.answers.get(key)
    if not isinstance(q, list) or not q:
        R.calls.append(["no_answer", key])
        return None
    a = q.pop(0) if len(q) > 1 else q[0]
    if isinstance(a, dict) and "raise" in a:
        raise exc(a["raise"], a.get("msg", ""))
    return copy.deepcopy(a)


def G(g):
    return f"G:{g.name}"


def fopt(o):
    return [o.path, o.native_dlss, o.dxvk, o.vr, o.opti_build, o.upscaler, o.remix_swap, o.gpu_pref, o.own_fg,
            o.feed_helper, o.vr_headset, o.fps_cap, o.highlight_protect, o.highlight_strength, o.highlight_threshold,
            dict(o.own_files)]


def mk_game(d):
    g = games.Game(name=d["name"], folder=Path(d["folder"]))
    if d.get("exe"):
        g.exe = Path(d["exe"])
    for k in ("bitness", "api", "api_why"):
        if k in d:
            setattr(g, k, d[k])
    return g


SUP = dict(recommended="", options=[], native_dlss=False, upscaler="", reason="", evidence=[], upscaler_evidence=[])


def wrap(name, orig, argf, stub, writer=False):
    """Record a top-level call; then the real function (read-only, real
    mode) or the script's answer."""
    def f(*a, **k):
        if R.depth:
            return orig(*a, **k)
        R.calls.append(["call", name] + argf(*a, **k))
        if R.real and not writer:
            R.depth += 1
            try:
                return orig(*a, **k)
            finally:
                R.depth -= 1
        return stub(ans(name), *a, **k)
    return f


def _prog(a, on_log=None, on_prog=None):
    for p, m in (a or {}).get("prog") or []:
        on_prog(p, m)
    for t in (a or {}).get("log") or []:
        on_log(t)


def table():
    def install_stub(a, g, opt, on_log=None, on_prog=None):
        _prog(a, on_log, on_prog)
        return types.SimpleNamespace(written=["f"] * int((a or {}).get("written") or 0),
                                     warnings=list((a or {}).get("warnings") or []),
                                     notes=list((a or {}).get("notes") or []))

    def prepare_stub(a, folder, on_log=None, on_prog=None):
        _prog(a, on_log, on_prog)
        return mk_game(a["g"])

    def uninstall_stub(a, g, on_log=None):
        for t in (a or {}).get("log") or []:
            on_log(t)

    def prev_stub(a, root):
        if a is None:
            return None
        return installer.Options(**{k: a[k] for k in ("vr_headset", "fps_cap", "highlight_protect",
                                                       "highlight_strength", "highlight_threshold") if k in a})

    def clip_stub(a, target, seconds=None, videos=None, on_log=None):
        for t in (a or {}).get("log") or []:
            on_log(t)
        return Path((a or {}).get("out") or "")

    return [
        (games, "manual", lambda t: [str(t)], lambda a, t: mk_game(a)),
        (installer, "wants_dxvk", lambda g: [G(g)], lambda a, g: a),
        (gpu, "detect", lambda: [], lambda a: tuple(a)),
        (gpu, "driver_version", lambda: [], lambda a: a),
        (community, "cached", lambda: [], lambda a: a),
        (dlss, "detect", lambda d, f, api, bits, sm, driver=None, shared=None, exe=None:
            [str(d), str(f), api, bits, sm, driver, str(exe)],
         lambda a, *x, **k: types.SimpleNamespace(**dict(SUP, **(a or {})))),
        (installer, "reliability", lambda g, r="feeder", *x, **k: [G(g), r], lambda a, *x, **k: tuple(a)),
        (gpu, "other_vendor", lambda: [], lambda a: a),
        (installer, "check_supported", lambda g: [G(g)], lambda a, g: tuple(a)),
        (gpu, "no_dlss_here", lambda: [], lambda a: a),
        (installer, "_own_fg_refusal", lambda root, opt: [str(root), opt.path, opt.own_fg], lambda a, *x: a),
        (installer, "launcher_warning", lambda g: [G(g)], lambda a, g: a),
        (prefs, "find_renodx", lambda *x, **k: [], lambda a, *x, **k: (Path(a) if a else None, [])),
        (installer, "plan", lambda g, o: [G(g), fopt(o)], lambda a, *x: a),
        (installer, "_mfg_warnings", lambda g, o, root, *x: [G(g), fopt(o), str(root)], lambda a, *x: a),
        (installer, "_gpu_pref_line", lambda root, g, o: [str(root), G(g), fopt(o)], lambda a, *x: a),
        (reshade_ini, "overlay_key_name", lambda default="Home": [default], lambda a, *x: a),
        (ownfg, "stored", lambda key: [key], lambda a, key: a),
        (ownfg, "identify", lambda picked: [str(picked[0])], lambda a, picked: tuple(a)),
        (ownfg, "store", lambda key, files: [key, [[str(x), str(y)] for x, y in files]], lambda a, *x: a, True),
        (prefs, "vulkan_games_or_none", lambda: [], lambda a: a),
        (vulkan, "cleanup_machine", lambda v: [v], lambda a, v: a, True),
        (installer, "uninstall", lambda g, on_log=None: [G(g)], uninstall_stub, True),
        (installer, "install", lambda g, opt, on_log=None, on_prog=None: [G(g), fopt(opt)], install_stub, True),
        (video, "default_dir", lambda: [], lambda a: Path(a), True),
        (video, "prepare", lambda folder, on_log=None, on_prog=None: [str(folder)], prepare_stub, True),
        (mirror, "default_dir", lambda: [], lambda a: Path(a), True),
        (mirror, "targets", lambda: [], lambda a: a, True),
        (mirror, "prepare", lambda folder, on_log=None: [str(folder)], prepare_stub, True),
        (mirror, "ready", lambda folder: [str(folder)], lambda a, *x: a, True),
        (mirror, "start", lambda folder, target: [str(folder), target], lambda a, *x: a, True),
        (installer, "options_from_manifest", lambda root: [str(root)], prev_stub),
        (installer, "own_file_problem", lambda kind, path, g, o: [kind, path, G(g), fopt(o)], lambda a, *x: a or ""),
        (installer, "preview", lambda g, o: [G(g), fopt(o)],
         lambda a, g, o: types.SimpleNamespace(blockers=list(a or []))),
        (clip, "record", lambda target, seconds=clip.DEFAULT_SECONDS, videos=None, on_log=None:
            [str(target), repr(float(seconds))], clip_stub, True),
    ]


def py_answer(req):
    global R
    R = Run(req)
    from core.ui import app as ui_app
    saved = []

    def patch(obj, name, val):
        saved.append((obj, name, getattr(obj, name)))
        setattr(obj, name, val)
    for row in table():
        mod, name, argf, stub = row[:4]
        writer = len(row) > 4 and row[4]
        patch(mod, name, wrap(f"{mod.__name__.split('.')[-1]}.{name}", getattr(mod, name), argf, stub, writer))
    patch(A, "_console", lambda: R.calls.append(["console"]))
    patch(ui_app, "run", lambda: (R.calls.append(["call", "app.run"]), ans("app.run"))[1] or 0)
    patch(A, "_self_check_rows", lambda: (R.calls.append(["call", "app.self_check_rows"]),
                                          [tuple(r) for r in ans("app.self_check_rows") or []])[1])
    old_lad = os.environ.get("LOCALAPPDATA")
    lad = req.get("lad")
    if lad:
        base = Path(lad) / "dlss5-autopilot"
        os.environ["LOCALAPPDATA"] = lad
        patch(prefs, "FILE", base / "settings.json")
        patch(net, "CACHE", base / "cache")
        patch(sources, "_API_CACHE", base / "api-cache")
    old_argv = sys.argv
    sys.argv = ["dlss5-autopilot.exe"] + list(req["argv"])
    out, err = io.StringIO(), io.StringIO()
    code = raised = None
    try:
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            try:
                code = A.main()
            except Exception as e:
                raised = type(e).__name__
    finally:
        sys.argv = old_argv
        for obj, name, val in reversed(saved):
            setattr(obj, name, val)
        if lad:
            if old_lad is None:
                os.environ.pop("LOCALAPPDATA", None)
            else:
                os.environ["LOCALAPPDATA"] = old_lad
        calls, R = R.calls, None
    return {"ok": {"out": out.getvalue(), "err": err.getvalue(), "code": code, "raised": raised, "calls": calls}}


# ---------------------------------------------------------------- the questions

def _defaults(game, player):
    return {
        "games.manual": [game], "installer.wants_dxvk": [None], "gpu.detect": [["NVIDIA GeForce RTX 4060 Ti", 89]],
        "gpu.driver_version": ["621.40"], "community.cached": [{}],
        "dlss.detect": [{"recommended": "feeder", "options": ["feeder", "optiscaler", "bridge"]}],
        "installer.reliability": [["beta", "the route mostly works"]], "gpu.other_vendor": [None],
        "installer.check_supported": [[True, ""]], "gpu.no_dlss_here": [None], "installer._own_fg_refusal": [""],
        "installer.launcher_warning": [""], "prefs.find_renodx": [None], "installer.plan": [["ReShade", "feeder"]],
        "installer._mfg_warnings": [[]], "installer._gpu_pref_line": [""], "reshade_ini.overlay_key_name": ["Home"],
        "ownfg.stored": [True], "ownfg.identify": [["sm86", [["C:\\d\\version.dll", "version.dll"]]]],
        "ownfg.store": [None], "prefs.vulkan_games_or_none": [None], "vulkan.cleanup_machine": [False],
        "installer.uninstall": [{"log": ["removed dxgi.dll", "restored the backup"]}],
        "installer.install": [{"log": ["fetching ReShade"], "prog": [[5, "downloading"], [100, "done " + "x" * 70]],
                               "written": 3, "warnings": []}],
        "video.default_dir": ["C:/Users/x/Videos/DLSS5 Player"],
        "video.prepare": [{"log": ["MPC-HC ready"], "prog": [[50, "ffmpeg"]], "g": player}],
        "mirror.default_dir": ["C:/Users/x/AppData/Local/dlss5-autopilot/mirror"],
        "mirror.targets": [["screen 1", "window: Notepad"]],
        "mirror.prepare": [{"log": ["      dlss5-mirror.exe -> C:\\m"], "g": player}],
        "mirror.ready": [False], "mirror.start": [None],
        "installer.options_from_manifest": [None], "installer.preview": [[]], "installer.own_file_problem": [""],
        "clip.record": [{"log": ["capture: Desktop Duplication, NVENC", "clip -> C:\\v\\g.mp4"],
                         "out": "C:\\v\\g.mp4"}],
        "app.self_check_rows": [[["lang", "nav.games = games", True], ["mirror", "dlss5-mirror.exe", True]]],
        "app.run": [0],
    }


def _argvs(t):
    out = [[], ["--help"], ["-h"], ["--version"], ["--bogus"], [t], [t, "--check"], [t, "--remove"],
           [t, "--remove", "--check"], [t, "--route", "optiscaler"], [t, "--route", "nope"], [t, "--route"],
           [t, "--check", "--route", "optiscaler", "--opti-build", "wilsjo2-mfg"], [t, "--opti-build", "bogus"],
           [t, "--route", "feeder", "--opti-build", "wilsjo2"], [t, "--opti-build"], [t, "--dxvk"], [t, "--no-dxvk"],
           [t, "--vr", "--remix-swap", "--no-gpu-pref", "--feed-helper", "--check"],
           [t, "--route", "optiscaler", "--own-fg", "SM86"], [t, "--own-fg", "sm86", "--check", "--route", "optiscaler"],
           [t, "--own-fg"], [t, "--own-fg", "C:/d/version.dll", "--route", "optiscaler"], [t, "--own-fg", "enabler"],
           ["--video"], ["--video", "D:/players/p"], ["--video", "--check"], ["--video", "--remove"],
           ["--video", "--route", "optiscaler", "--check"], ["--mirror"], ["--mirror", "Notepad"],
           ["--mirror", "screen 1", "--route", "optiscaler"], ["--mirror", "--check"], ["--mirror", "--remove"],
           ["--mirror", "--remove", "Notepad"], ["--mirror", "--video"], ["--mirror", "a", "b"], [t, t], ["--route", "remix", t], [t, "--route", "uplift"],
           [t, "--route", "remix"], ["--check", "-x", t], [t, "--route", t],
           # --clip (3.0 gate: the Rust exe had no branch and installed the
           # auto route into the exe's folder) and its --seconds
           ["--clip", t], ["--clip", t, "--seconds", "7.5"], ["--seconds", "9", "--clip", t], ["--clip"],
           ["--clip", "--seconds", "5"], ["--clip", t, "--seconds"], ["--clip", t, "--seconds", "x"],
           ["--clip", t, "--seconds", "nan"], ["--clip", t, "--seconds", "1e1"], ["--clip", "-q"],
           [t, "--seconds", "20"], ["--seconds", "20"], ["--seconds"],
           ["--self-check"], ["--self-check", t],
           # headset mode, frame cap, highlight protect; a reinstall keeps the record's
           [t, "--fps-cap", "60"], [t, "--route", "optiscaler", "--fps-cap", "60", "--check"],
           [t, "--route", "optiscaler", "--fps-cap", "0"], [t, "--fps-cap"], [t, "--fps-cap", "1001"],
           [t, "--fps-cap", "-5"], [t, "--fps-cap", "6x"], [t, "--fps-cap", "\u0666\u0660"],
           [t, "--fps-cap", "00060"], [t, "--fps-cap", "0060"],
           [t, "--highlight-protect"], [t, "--route", "optiscaler", "--highlight-protect"],
           [t, "--no-highlight-protect"], [t, "--highlight-protect", "--no-highlight-protect", "--check"],
           [t, "--vr-headset"], [t, "--vr", "--vr-headset", "--check"], [t, "--vr", "--no-vr-headset"],
           [t, "--route", "optiscaler", "--vr", "--vr-headset"],
           # --own kind=path (3.0 gate H1): good, bad kind, missing file, repeated, malformed
           [t, "--own", "dlssnr=C:/d/nvngx_dlssnr.dll"], [t, "--own", "bogus=C:/d/x.dll", "--check"],
           [t, "--own", "dlssnr=C:/missing.dll", "--own", "reshade=C:/d/ReShade64.dll"],
           [t, "--own", "dlssnr=C:/a.dll", "--own", "dlssnr=C:/b.dll", "--check"],
           [t, "--own"], [t, "--own", "dlssnr"], [t, "--own", "=C:/x"], [t, "--own", "dlssnr="],
           [t, "--own", "reshade=C:/r=1.dll", "--route", "feeder"], ["--own", "dlssnr=" + t]]
    return out


def _perturb(d):
    keys = sorted(d)
    out = [{}]
    for k in keys:
        out.append({k: [{"raise": "OSError", "msg": f"{k} broke\ndetail"}]})
    out += [
        {"installer.install": [{"raise": "InstallError", "msg": "Nothing of it was left.\n\nlocked"}]},
        {"installer.install": [{"raise": "RuntimeError", "msg": "boom"}], "app.run": [3]},
        {"installer.install": [{"written": 2, "warnings": [
            "The install finished and its files are in place, but no record was saved.", "second"]}]},
        {"installer.install": [{"written": 1, "warnings": ["just a warning"]}], "installer.wants_dxvk": ["MGS V"]},
        {"gpu.detect": [[None, None]], "gpu.other_vendor": ["AMD"]},
        {"gpu.detect": [["", None]]},
        {"gpu.detect": [[1, 2, 3]]},
        {"gpu.driver_version": [None], "dlss.detect": [{"recommended": "native", "options": ["native", "optiscaler"],
                                                        "native_dlss": True, "evidence": ["a", "b", "c", "d"],
                                                        "reason": "because"}]},
        {"dlss.detect": [{"recommended": "optiscaler", "options": ["optiscaler", "feeder"], "upscaler": "xess",
                          "upscaler_evidence": ["libxess.dll"]}], "gpu.detect": [["RTX 3080", 86]]},
        {"dlss.detect": [{"recommended": "remix", "options": ["remix"]}]},
        {"dlss.detect": [{"recommended": "uplift", "options": ["uplift", "feeder"]}]},
        {"dlss.detect": [{"recommended": "weird", "options": ["weird"]}]},
        {"dlss.detect": [{"recommended": "optiscaler", "options": ["optiscaler"], "upscaler": "bogus"}]},
        {"games.manual": [{"name": "Nothing", "folder": "C:\\nothing"}]},
        {"installer.check_supported": [[False, "32-bit Vulkan is not reached"]]},
        {"gpu.no_dlss_here": ["GTX 16 has no tensor cores"], "installer.launcher_warning": ["a launcher"],
         "prefs.find_renodx": ["C:\\dl\\renodx-game.addon64"], "installer._mfg_warnings": [["mfg w1", "mfg w2"]],
         "installer._gpu_pref_line": ["High performance"]},
        {"installer._own_fg_refusal": ["no version.dll"], "ownfg.stored": [[]]},
        {"ownfg.identify": [{"raise": "OwnFgError", "msg": "not a known dll"}]},
        {"ownfg.identify": [{"raise": "PermissionError", "msg": "denied"}]},
        {"ownfg.identify": [{"raise": "ValueError", "msg": "odd"}]},
        {"vulkan.cleanup_machine": [True], "prefs.vulkan_games_or_none": [[]]},
        {"video.prepare": [{"raise": "RateLimited" if False else "OSError", "msg": "offline"}]},
        {"mirror.ready": [True]},
        {"mirror.ready": [True], "mirror.start": [{"raise": "MirrorError", "msg": "game.exe is running."}]},
        {"mirror.start": [{"raise": "RuntimeError", "msg": "odd"}]},
        {"mirror.prepare": [{"raise": "MirrorError", "msg": "this build carries no dlss5-mirror.exe"}]},
        {"mirror.prepare": [{"raise": "PermissionError", "msg": "denied"}]},
        {"mirror.prepare": [{"raise": "ValueError", "msg": "odd"}]},
        {"mirror.targets": [[]]},
        {"reshade_ini.overlay_key_name": ["F12"], "installer.reliability": [["stable", "x"], ["experimental", "y"]]},
        {"installer.preview": [["Cheeky files are here", "Mod Organizer 2 folder"]]},
        {"installer.preview": [["the old Radeon"]]},
        {"installer.own_file_problem": ["'bogus' is not a component that can come from your own file."]},
        {"installer.own_file_problem": ["", "C:/missing.dll does not exist."]},
        {"installer.options_from_manifest": [{"vr_headset": True, "fps_cap": 90, "highlight_protect": True,
                                              "highlight_strength": 40, "highlight_threshold": 80}]},
        {"installer.options_from_manifest": [{"fps_cap": 60}],
         "dlss.detect": [{"recommended": "optiscaler", "options": ["optiscaler", "feeder"]}]},
        {"dlss.detect": [{"recommended": "amd", "options": ["amd", "feeder"]}],
         "installer.install": [{"written": 4, "warnings": [], "notes": ["dlssnr-amd version: v1 (optiscaler)",
                                                                       "End opens NR Control"]}]},
        {"clip.record": [{"raise": "ClipError", "msg": "ffmpeg was not found"}]},
        {"clip.record": [{"raise": "ValueError", "msg": "seconds must be between 3 and 120"}]},
        {"clip.record": [{"raise": "PermissionError", "msg": "denied"}]},
        {"clip.record": [{"raise": "RuntimeError", "msg": "odd"}]},
        {"app.self_check_rows": [[["lang", "nav.games = nav.games", False], ["mirror", "dlss5-mirror.exe", True]]]},
    ]
    return out


def _real_questions(base, games_):
    lad = str(base / "lad")
    rg = base / "realgame"
    make_pe(rg / "bin" / "Game-Win64.exe", 64, imports=["d3d12.dll", "kernel32.dll"])
    make_pe(base / "old32" / "old.exe", 32, imports=["d3d9.dll"])
    (base / "empty").mkdir(exist_ok=True)
    touch(base / "own" / "version.dll", b"MZ not really a dll")
    folders = [str(rg), str(base / "old32"), str(base / "empty")] + [str(g) for g in games_]
    writers = {"installer.uninstall": [{"log": ["x"]}], "installer.install": [{"written": 0, "warnings": []}],
               "vulkan.cleanup_machine": [False], "ownfg.store": [None], "app.run": [0],
               "video.default_dir": ["C:/v"], "video.prepare": [{"raise": "OSError", "msg": "no"}]}
    for f in folders:
        for extra in ([], ["--route", "optiscaler"], ["--route", "feeder", "--feed-helper"], ["--dxvk", "--vr"],
                      ["--route", "optiscaler", "--opti-build", "wilsjo2-mfg"], ["--own-fg", "sm86"],
                      ["--route", "optiscaler", "--own-fg", str(base / "own" / "version.dll")]):
            yield {"op": "run", "mode": "real", "lad": lad, "argv": [f, "--check"] + extra, "answers": writers}
    yield {"op": "run", "mode": "real", "lad": lad, "argv": ["--remove", str(base / "empty")], "answers": writers}
    yield {"op": "run", "mode": "real", "lad": lad, "argv": ["--version"], "answers": writers}


def requests(base: Path, games_: list[Path]):
    touch(base / "g" / "bin" / "g.exe")
    touch(base / "g" / "bin" / "dlss5-autopilot.json", '{"path": "feeder", "files": ["dxgi.dll"]}')
    touch(base / "p" / "mpc-hc64.exe")
    game = {"name": "The G\u00e4me", "folder": str(base / "g"), "exe": str(base / "g" / "bin" / "g.exe"),
            "bitness": 64, "api": "DX12", "api_why": "imports d3d12.dll"}
    g32 = dict(game, bitness=32, api="DX11", name="Old")
    player = {"name": "DLSS5 Player", "folder": str(base / "p"), "exe": str(base / "p" / "mpc-hc64.exe"),
              "bitness": 64, "api": "DX11"}
    d = _defaults(game, player)
    t = str(base / "g")
    for argv in _argvs(t):
        for p in _perturb(d):
            yield {"op": "run", "mode": "stub", "argv": argv, "answers": dict(d, **p)}
    for argv in ([t], [t, "--route", "feeder"], [t, "--check"]):
        yield {"op": "run", "mode": "stub", "argv": argv,
               "answers": dict(d, **{"games.manual": [g32], "dlss.detect": [{"recommended": "feeder",
                                                                             "options": ["feeder"]}]})}
    yield from _real_questions(base, games_)


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
# The twin is core/'s own cli()/main() with the port's edits made to their
# source text, compiled into dlss5_autopilot's namespace for py_fixed only.
import inspect as _inspect  # noqa: E402

_EDITS = {
    "app-args": [
        ("main", '''    if "--route" in args and args.index("--route") + 1 < len(args):
        route = args[args.index("--route") + 1]
        args.remove(route)
''', '''    if "--route" in args:
        if args.index("--route") + 1 >= len(args):
            _console()
            print("error: --route takes the name of a route", file=sys.stderr)
            return 2
        route = args.pop(args.index("--route") + 1)
'''),
        ("main", '''    if "--opti-build" in args and args.index("--opti-build") + 1 < len(args):
        _console()      # the exe has no console of its own; errors below need one
        opti_build = args[args.index("--opti-build") + 1]
        args.remove(opti_build)
''', '''    if "--opti-build" in args:
        _console()      # the exe has no console of its own; errors below need one
        opti_build = (args.pop(args.index("--opti-build") + 1)
                      if args.index("--opti-build") + 1 < len(args) else "\\0")
'''),
        ("main", '''        picked = args[args.index("--own-fg") + 1]
        args.remove(picked)
''', '''        picked = args.pop(args.index("--own-fg") + 1)
'''),
    ],
}


def _twin_fn(name, edits):
    src = _inspect.getsource(getattr(A, name))
    for fn, old, new in edits:
        if fn == name:
            assert src.count(old) == 1, (name, old[:50])
            src = src.replace(old, new)
    ns = {}
    exec(compile(src, A.__file__, "exec"), A.__dict__, ns)
    return ns[name]


def _with(ids, req):
    edits = [e for i in ids for e in _EDITS[i]]
    saved = {n: getattr(A, n) for n in ("cli", "main")}
    twins = {n: _twin_fn(n, edits) for n in saved}
    for n, f in twins.items():
        setattr(A, n, f)
    try:
        return py_answer(req)
    finally:
        for n, f in saved.items():
            setattr(A, n, f)


def py_fixed(req):
    ans = _with(list(_EDITS), req)
    orig = py_answer(req)
    if ans == orig:
        return None
    for fid in _EDITS:
        if _with([fid], req) != orig:
            return {"id": fid, "ans": ans}
    return {"id": "+".join(_EDITS), "ans": ans}
