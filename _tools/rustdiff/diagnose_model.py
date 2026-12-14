r"""core/diagnose/model.py against the port.

The constants are compared whole (every phrase byte for byte, and each
pattern's own text). Every pattern is put to search, finditer and sub
(_HOOK_ADDRESSES) over each of the 185 recorded reports - whole and line
by line - and over hand-made lines for every branch: the bridge's format
strings with %.1f written with a comma (#69), the crash block with and
without its "in:" line, Unicode digits and spaces, re.I's dotted and
dotless i, words glued to "ms". drop_never_ran takes findings with
missing and non-str fields; Report its defaults and add(); _layer_state
the vulkan diff's fake registry (and this machine's, read-only);
_user_data_roots and STANDALONE_LOG every environment shape.
"""
from __future__ import annotations

import ast
import itertools
import os
import types
from pathlib import Path

from core.diagnose import model

from . import vulkan as vd

REPORTS = Path(__file__).resolve().parent.parent / "reports"

PATS = [
    ("_BRIDGE_ATTACHED", model._BRIDGE_ATTACHED),
    ("_BRIDGE_FRAME", model._BRIDGE_FRAME),
    ("_BRIDGE_CALLED", model._BRIDGE_CALLED),
    ("_BRIDGE_CREATE_FAILED", model._BRIDGE_CREATE_FAILED),
    ("_BRIDGE_STATS", model._BRIDGE_STATS),
] + [(f"_BRIDGE_STOPS[{i}]", p) for i, p in enumerate(model._BRIDGE_STOPS)] + [
    ("_BRIDGE_FAILED", model._BRIDGE_FAILED),
    ("_BRIDGE_FAULTED", model._BRIDGE_FAULTED),
    ("_BRIDGE_CRASH", model._BRIDGE_CRASH),
    ("_BRIDGE_REGISTERED", model._BRIDGE_REGISTERED),
    ("_FEED_SESSION", model._FEED_SESSION),
    ("_FEED_GOT_RUNTIME", model._FEED_GOT_RUNTIME),
    ("_DISPATCH_MS", model._DISPATCH_MS),
    ("_HOOK_ADDRESSES", model._HOOK_ADDRESSES),
    ("_SCAN_NOISE", model._SCAN_NOISE),
]


def _span(m):
    return [m.start(), m.end(), [None if g is None else [m.start(i + 1), m.end(i + 1), g]
                                 for i, g in enumerate(m.groups())]]


def _consts():
    out = {}
    for k in ("FEED_LOG", "RESHADE_LOG", "BRIDGE_LOG", "MANIFEST", "UPSTREAM_ADDON_NAME",
              "UPSTREAM_PANEL", "NATIVE_ADDON_NAME", "STANDALONE_ADDON_NAME", "UPLIFT_ADDON_NAME",
              "STANDALONE_PANEL", "_STANDALONE_SESSION", "_STANDALONE_NO_RUNTIME", "FEED_SHADERS",
              "_DEPTH_HINT", "_COMPILER_FIX", "NEVER_RAN_SAID", "_RESHADE_SESSION", "_OURS_IN_STACK",
              "_NGX_IN_STACK", "LEGACY_MANIFESTS", "_OUR_MARKS", "_INSTALL_FRAMES", "_CRASH_CAUSES",
              "_CORE_NAMES", "OPTI_LOG", "_INPUT_SEEN", "_INPUT_NEVER", "VULKAN_LAYER", "_RAN_LOOK",
              "_RAN_PARENTS", "_RAN_ENTRIES", "_RAN_PER_DIR", "_RAN_SECONDS", "_RAN_SKIP_SUFFIX",
              "_RAN_SKIP_PART", "_RAN_NOT_EVIDENCE", "_RAN_MARGIN", "_RAN_CONTAINERS", "_RAN_NOT_A_NAME",
              "_RESHADE_KEEP", "_RESHADE_GOT_GOING", "_RESHADE_STARTED", "_RESHADE_FIRM",
              "_RESHADE_ALSO", "_RESHADE_DECIDES", "RR_RUNTIME", "_BACKUP_SUFFIX"):
        v = getattr(model, k)
        out[k] = [list(x) if isinstance(x, tuple) else x for x in v] if isinstance(v, tuple) else v
    out["HOST_LOG"] = str(model.HOST_LOG)
    out["OK"] = [model.OK, model.WARN, model.BAD, model.INFO]
    out["_SHARED_MODULES"] = sorted(model._SHARED_MODULES)
    out["_RAN_SKIP"] = sorted(model._RAN_SKIP)
    out["PROVIDER_FX"] = [[k, v] for k, v in model.PROVIDER_FX.items()]
    out["patterns"] = [[n, p.pattern] for n, p in PATS]
    return out


def _standalone_expr():
    """The STANDALONE_LOG expression as model.py spells it, evaluated now."""
    src = Path(model.__file__).read_text(encoding="utf8")
    for node in ast.parse(src).body:
        if isinstance(node, ast.Assign) and any(getattr(t, "id", "") == "STANDALONE_LOG" for t in node.targets):
            code = compile(ast.Expression(node.value), model.__file__, "eval")
            return eval(code, dict(vars(model)))
    raise LookupError("STANDALONE_LOG")


def _env(req, fn):
    old = {}
    for k, v in (req.get("env") or {}).items():
        old[k] = os.environ.get(k)
        if v is None:
            os.environ.pop(k, None)
        else:
            os.environ[k] = v
    try:
        return fn()
    finally:
        for k, v in old.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v


def py_answer(req):
    op = req["op"]
    try:
        if op == "consts":
            return {"ok": _consts()}
        if op == "re":
            t = req["text"]
            out = {}
            for n, p in PATS:
                m = p.search(t)
                out[n] = {"search": None if m is None else _span(m),
                          "finditer": [_span(x) for x in p.finditer(t)]}
            out["sub"] = model._HOOK_ADDRESSES.sub("", t)
            return {"ok": vd.pua(out)}
        if op == "report":
            r = model.Report(**(req.get("init") or {}))
            for a in req.get("adds", []):
                r.add(*a)
            from dataclasses import asdict
            return {"ok": asdict(r)}
        if op == "drop_never_ran":
            fs = [types.SimpleNamespace(**f) for f in req["findings"]]
            kept = model.drop_never_ran(fs)
            return {"ok": [i for i, f in enumerate(fs) if any(f is k for k in kept)]}
        if op == "drop_never_ran_findings":
            fs = [model.Finding(*f) for f in req["findings"]]
            return {"ok": [[f.level, f.title, f.detail] for f in model.drop_never_ran(fs)]}
        if op == "install_modules":
            return {"ok": sorted(model._install_modules())}
        if op == "install_modules_fallback":
            return {"ok": sorted({f[:-3] for f in model._INSTALL_FRAMES} - model._SHARED_MODULES)}
        if op == "user_data_roots":
            return {"ok": _env(req, lambda: [str(p) for p in model._user_data_roots()])}
        if op == "standalone_log":
            return {"ok": _env(req, lambda: str(_standalone_expr()))}
        if op == "layer_state":
            def call(_log):
                return list(model._layer_state(req["man"]))
            a = vd.run(req, call)["ok"]
            return {"ok": {"r": a["r"], "files": a["files"]}}
    except Exception as e:
        return {"err": type(e).__name__}
    return {"err": f"unknown op {op}"}


# -------------------------------------------------------------- questions

T = "12:34:56.789  "
LINES = [
    T + "dlss5-bridge 1.4.12 (built Nov  3 2026 10:00:00) attached.",
    T + "dlss5-bridge v1.4.11-rc (built x) attached. trailing",
    "12:34:56.789\tdlss5-bridge 1.4 (built a\nb) attached.",
    "\u0661\u0662:34:56.789  dlss5-bridge 1 (built z) attached.",
    "12:34:56.789\u3000dlss5-bridge 1\u00a0(built z) attached.",
    "12:34:56.789\x1cdlss5-bridge 1 (built z) attached.",
    "12:34:56.789\u200bdlss5-bridge 1 (built z) attached.",
    "x\n" + T + "dlss5-bridge 2 (built q) attached.\r\n" + T + "dlss5-bridge 3 (built r) attached.",
    "x\r" + T + "dlss5-bridge 2 (built q) attached.",
    T + "[bridge] frame 1 delivered (1920x1080)",
    T + "[bridge] D3D12 frame 1801 delivered (2560x1440)",
    T + "[synth] Vulkan frame 3601 delivered (3840x2160)",
    T + "[bridge] 600 frames delivered so far.",
    T + "[synth] 1200 frames delivered so far",
    T + "[vkmirror] frame 42 recorded (1920x1080)",
    T + "[vkmirror] frame \u0664\u0662 recorded",
    T + "[bridge] frame  1 delivered",
    T + "[bridge] evaluate failed with result 0xBAD00005, NVSDK_NGX_Result_FAIL_InvalidParameter",
    T + "[bridge] evaluate failed with result 0xbad0000, short",
    T + "[bridge] CreateFeature failed with result 0xBAD00002, NVSDK_NGX_Result_FAIL_FeatureNotSupported",
    T + "[bridge] CreateFeature failed with result 0xBAD00002,\u00a0x",
    T + "[bridge] feature ready (1920x1080)",
    "EvaluateFeature calls: 0", "EvaluateFeature calls: 12", "EvaluateFeature calls: \u0661",
    T + "[bridge] 1800 frames: bridge CPU 0.42 ms/frame | frame interval 16.67 ms (60.0 fps)",
    T + "[bridge] 1800 frames: bridge CPU 0,42 ms/frame | frame interval 16,67 ms (59,9 fps)",
    T + "[bridge] 1800 frames: bridge CPU .,. ms/frame | frame interval , ms (. fps)",
    T + "[bridge] \u0661\u0668 frames: bridge CPU \u0660.4 ms/frame | frame interval 1 ms (\u0666\u0660 fps)",
    T + "[bridge] stopped: three evaluates in a row failed. The game renders normally",
    T + "[bridge] stopped: a. b. c. The game renders normally. stopped: d. The game renders normally",
    T + "[bridge] stopped: . The game renders normally",
    T + "[bridge] evaluate raised exception 0xC0000005 -- disabling",
    T + "[synth] the D3D12 evaluate raised exception 0xC0000005 after 123 delivered frames",
    T + "[synth] optical flow: the driver's optical flow engine has stopped",
    T + "[synth] the session on the private D3D11 device has stopped",
    T + "[vkmirror] the game created no swap chain. The game's own DLSS was forwarded",
    T + "[bridge]   it faulted in nvngx_dlssd.dll+0x1234",
    T + "[synth]\tit faulted in C:\\Windows\\System32\\d3d12core.dll\r\nnext",
    T + "[bridge]it faulted in x",
    "### CRASH RECORDED ### 12:00\nline a\nexception 0xC0000005 at 0x1234\n  faulting module in: nvngx_dlssd.dll\n",
    "### CRASH RECORDED ###\nexception 0xC0000005\nin: a in: b\n",
    "### CRASH RECORDED ###\nexception 0xC0000005\nbin: x\n",
    "### CRASH RECORDED ###\nexception 0xC0000005\n\u00b2in: x\n",
    "### CRASH RECORDED ###\nexception 0xC0000005\n\u0301in: x\n",
    "### CRASH RECORDED ###\nexception 0xC0000005\n_in: x in: y\n",
    "### CRASH RECORDED ###\nexception 0xC0000005\nin: \n",
    "### CRASH RECORDED ###\nexception 0xC0000005\nin: ",
    "### CRASH RECORDED ###\nexception 0xC0000005\n",
    "### CRASH RECORDED ###\nexception 0xC0000005",
    "### CRASH RECORDED ###\na\nb\nc\nd\nexception 0xC0000005\nin: z\n",
    "### CRASH RECORDED ###\na\nb\nc\nexception 0xC0000005 exception 0xDEADBEEF\nx in: y\n",
    "### CRASH RECORDED ###\r\nexception 0xC0000005\r\nin: z\r\n",
    "### CRASH RECORDED ### x\n### CRASH RECORDED ###\nexception 0x00000001\nin: q\n",
    '12:00:00:123 [x] Registered add-on "DLSS 5 Bridge" v1.4',
    '12:00:00.123 Registered add-on "DLSS 5 Bridge"',
    'a\n12:00:00.123 | INFO | Registered add-on "DLSS 5 Bridge"\n',
    "12:00:00.123 dlss5-feed 1.18.0 attached.",
    "12:00:00.123 dlss5-feed-beta attached; loader notifications unavailable.",
    "1:2 dlss5-feed\u00a0x attached.",
    "\u0661:\u0662 dlss5-feedX attached;",
    "12:00 dlss5-feed attached",
    "effect runtime initialised", "Runtime 0x1234 initialised", "RUNTIME_ab initialis", "runtime \u0130 initialis",
    "EFFECTS:", "Techn\u0130que", "techn\u0131que", "TECHNIQUE", "building: x", "Feature Ready",
    "SESS\u0130ON READY", "se\u017f\u017fion ready", "frame 12", "FRAME \u0661", "frame x",
    "r\u0130ntime", "runtime \u0345 initialis", "runtime \u00b2 initialis",
    "dispatch 1.25 ms", "dispatch 1,25ms", "12msx", "12 ms.", "12 ms_", "12 ms\u00b2", "12 ms\u0301",
    "1.2.3 ms", "\u0661\u0662 ms", "12\u00a0ms", "12\u3000ms!", "ms 12", "12 mss 3 ms",
    "hook with 0x7FF => 0x1A2B and with 0xabc => 0xdef", " with 0x => 0x1", "x with 0xg => 0x1",
    "scan C:\\Games: 12 found", "scan x: \u0661 found", "is not readable yet", "an earlier install is recorded in X",
    "the store names", "could not read x", "could not read", "no executable under C:",
    "inspected 4000 files in 1.25s", "checked a in b in 1.s", "scan: x is the same executable",
    "stopped looking for", "inspected  in 1s",
    "", "\n", "\x00", "\ufeff" + T + "dlss5-bridge 1 (built z) attached.",
    "\U0001f600" * 3 + T + "[bridge] frame 7 delivered",
]


def _texts():
    yield from LINES
    yield "\n".join(LINES)
    yield "\r\n".join(LINES)
    for p in sorted(REPORTS.glob("*.txt")):
        t = p.read_text(encoding="utf8", errors="replace")
        yield t
        for ln in t.splitlines():
            if ln.strip():
                yield ln


def requests(base: Path, games):
    yield {"op": "consts"}
    yield {"op": "install_modules"}
    yield {"op": "install_modules_fallback"}
    seen = set()
    for t in _texts():
        if t in seen:
            continue
        seen.add(t)
        yield {"op": "re", "text": t}
    # drop_never_ran
    phrases = list(model.NEVER_RAN_SAID) + ["has not been started", "older than the install",
                                            "PLAY ONCE AND CHECK AGAIN", "own files changed after the install"]
    for a, b in itertools.product(phrases + ["", "x"], repeat=2):
        yield {"op": "drop_never_ran", "findings": [{"title": a, "detail": b}, {"title": a}, {"detail": b}, {}]}
        yield {"op": "drop_never_ran_findings", "findings": [["warn", a, b], ["ok", b, a]]}
    split = [{"title": "has not been started since", "detail": "the install"},
             {"title": "play once and", "detail": "check again"},
             {"title": "x has not been started since the", "detail": "install"},
             {"title": 5, "detail": None}, {"title": ["has not been run since installing"]},
             {"title": {"k": "predates this install"}}, {"title": True, "detail": 1.5},
             {"title": "a\u0130", "detail": "is older than the install"}]
    yield {"op": "drop_never_ran", "findings": split}
    for f in split:
        yield {"op": "drop_never_ran", "findings": [f]}
    # Report
    yield {"op": "report"}
    yield {"op": "report", "init": {"ran": True, "verdict": "Working.", "route": "feeder",
                                    "log_time": "12:00", "never_ran": True, "no_record": True},
           "adds": [["ok", "t"], ["bad", "t2", "d2"], ["info", "", ""]]}
    yield {"op": "report", "init": {"bogus": 1}}
    yield {"op": "report", "adds": [["warn", "\u00e7\U0001f600", "\n\t"]]}
    # _layer_state on the fake registry
    for world in vd._worlds(base):
        for man in ({}, {"bitness": 32}, {"bitness": 64}, {"bitness": 32.0}, {"bitness": "32"},
                    {"bitness": True}, {"bitness": None}):
            q = vd.Q(base)
            world(q)
            yield q.req("layer_state", man=man)
    for man in ([], "x", 5, None, [["bitness", 32]]):
        q = vd.Q(base)
        yield q.req("layer_state", man=man)
    for man in ({}, {"bitness": 32}):
        yield {"op": "layer_state", "live": True, "man": man}
    # the environment
    envs = [{}, {"LOCALAPPDATA": None}, {"LOCALAPPDATA": ""}, {"APPDATA": None}, {"APPDATA": ""},
            {"LOCALAPPDATA": None, "APPDATA": None}, {"LOCALAPPDATA": "C:/x//y/", "APPDATA": "rel\\a"},
            {"LOCALAPPDATA": "C:\\", "APPDATA": "C:"}, {"LOCALAPPDATA": "\u00e7\u65e5"},
            {"USERPROFILE": None}, {"USERPROFILE": ""}, {"USERPROFILE": None, "HOMEPATH": None},
            {"USERPROFILE": None, "HOMEPATH": "\\Users\\x", "HOMEDRIVE": "D:"},
            {"USERPROFILE": None, "HOMEPATH": "\\Users\\x", "HOMEDRIVE": None},
            {"LOCALAPPDATA": None, "USERPROFILE": None, "HOMEPATH": None}]
    for env in envs:
        yield {"op": "user_data_roots", "env": env}
        yield {"op": "standalone_log", "env": env}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
_LOCAL = os.environ.get("LOCALAPPDATA") or ""


def py_fixed(req):
    op = req.get("op")
    if op == "layer_state" and isinstance(req.get("man"), dict):
        b = req["man"].get("bitness")
        if isinstance(b, str) and b.strip() == "32":
            # diagnose-bitness: text "32" is 32
            return {"id": "diagnose-bitness", "ans": py_answer(dict(req, man=dict(req["man"], bitness=32)))}
    if op == "standalone_log":
        a = py_answer(req)
        if a.get("err") == "RuntimeError" and _LOCAL:
            # diagnose-standalone-log: Windows' own LocalAppData folder
            return {"id": "diagnose-standalone-log",
                    "ans": {"ok": str(Path(_LOCAL) / "RHI" / "Logs" / "standalone-dlssnr.log")}}
    return None


FIXED = [
    {"id": "diagnose-standalone-log",
     "req": {"op": "standalone_log", "env": {"LOCALAPPDATA": None, "USERPROFILE": None, "HOMEPATH": None}},
     "py": {"err": "RuntimeError"},
     "rs": {"ok": str(Path(_LOCAL) / "RHI" / "Logs" / "standalone-dlssnr.log")}},
]
