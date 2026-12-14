r"""core/wincrash.py against the port.

Two halves. The parsing half (last_crash's reading of Get-WinEvent's text,
describe, made_by, ours/ambiguous) is fed recorded and hand-made event text:
every provider shape, module as a name or a path, bare/odd exception codes,
locale-formatted and broken dates, Unicode digits, missing fields, garbage,
and arguments of the wrong type. The fetching half asks this machine's real
event log and registry from both sides, read-only: the PowerShell text that
comes back must be the same, and so must the answer.
"""
from __future__ import annotations

import winreg
from pathlib import Path

from core import wincrash

# A slice of this machine's real output (2026-11-26), then hand-made lines.
REAL = (
    "2026-11-22T10:04:13|Application Error|asobideck.exe~0.0.0.0~6af65127~nvoglv64.dll~32.0.16.2114~"
    "6ae0fa77~c0000005~0000000000eb84a5~32716~134398147159153639~D:\\SteamLibrary\\steamapps\\common\\"
    "Asobi\\asobideck.exe~C:\\WINDOWS\\System32\\DriverStore\\FileRepository\\nv_dispi.inf_amd64_cee48bd6"
    "d33f95ab\\nvoglv64.dll~e36defb9-30ed-4678-aa83-f7d749f23544~~\n"
    "2026-11-20T14:28:34|Application Error|nvcontainer.exe~1.51.3806.6365~6a16d2e6~NvVqPlugin64.dll~"
    "0.0.0.8~69438fae~c0000005~000000000001accb~34440~134396584213304323~C:\\Program Files\\NVIDIA "
    "Corporation\\NvContainer\\nvcontainer.exe~C:\\x\\NvVqPlugin64.dll~879cdf80~~\n"
    "2026-11-15T03:59:24|Application Error|Strategia2026.exe~0.37.0.0~6af92af7~Strategia2026.exe~"
    "0.37.0.0~6af92af7~c0000409~000000000110add9~40220~1343~C:\\a\\Strategia2026.exe~C:\\a\\"
    "Strategia2026.exe~9ded6ba7~~\n"
)

LINES = [
    # hang: exe, version, pid, start, ... no module
    "2026-11-24T08:00:00|Application Hang|Game.exe~1.0.0.0~1a2b~01d9~5000~C:\\G\\Game.exe~abc~~~",
    # .NET Runtime: one multi-line message property
    "2026-11-24T07:59:00|.NET Runtime|Application: Game.exe\nFramework Version: v4.0.30319\n"
    "Description: The process was terminated due to an unhandled exception.",
    "2026-11-24T07:00:00|Application Error|Game.exe~1.0~5f~reshade64.addon64~6.0~5f~c0000005~00ab~1",
    "2026-11-24T06:00:00|Application Error|GAME.EXE~1.0~5f~C:\\Windows\\System32\\dxgi.dll~10.0~5f~"
    "C0000409~00ab",
    "2026-11-24T05:00:00|Application Error|Game.exe~1.0~5f~1.0~d3d9.DLL~5f~0xc0000005~00ab",
    "2026-11-24T04:00:00|Application Error|Game.exe~1.0~5f~foo~bar~nvngx.dll.addon64~c000000g",
    "2026-11-24T03:00:00|Application Error|Game.exe~1.0~5f~a.sys~x~y~ c0000374 ~",
    "2026-11-24T02:00:00|Application Error|Game.exe~1.0~5f~a.SYS",
    "2026-11-24T01:00:00|Application Error|1.0~Game.exe~5f~libcef.dll~x~y~c0000005",
    "  2026-11-23T23:00:00|Application Error|Game.exe~1.0~5f~ucrtbase.dll~x~y~c0000005  ",
    "2026-11-23T22:00:00|Application Error|Game.exe~1.0~5f~\u0130MAGE.DLL~x~y~c0000005",
    "2026-11-23T21:00:00|Application Error|Game.exe~1.0~5f~x.dll~x~y~c00000050",
    "2026-11-23T20:00:00|Application Error|Game.exe|1.0|extra~pipes~x.dll",
    "2026-11-23T19:00:00|Application Error",
    "garbage line without pipes",
    "||",
    "|||~~~~~~",
    "",
    "2026-11-23T18:00:00|Application Error|Game.exe",
    "2026-11-23T17:00:00|Application Error|Game.exe~~~~~~~~~~~~~~~",
    "2026-11-23T16:00:00|Application Error|Game.exe~a~b~c.exe~d~e~F0F0F0F0~\u0085after-nel",
    "2026-11-23T15:00:00|Application Error|\u011eame.exe~1~2~\u011eame.exe~4~5~c0000005",
    "2026-11-23T14:00:00|Application Error|Game.exe~1~2~ OptiScaler.dll ~4~5~c0000005",
]

# locale-formatted, broken and odd dates, each on an otherwise valid crash
DATES = [
    "2026-11-24T10:00:00", "2026-11-24t10:00:00", "26.11.2026 10:04:13", "11/26/2026 10:04:13 AM",
    "2026-11-24 10:00:00", "2026-11-24T10:00", "2026-11-24T10:00:00Z", "2026-11-24T10:00:00.123",
    "2024-02-29T00:00:00", "2026-02-29T00:00:00", "2026-04-31T00:00:00", "0000-01-01T00:00:00",
    "9999-12-31T23:59:61", "2026-1-5T1:2:3", "2026-01- 5T 1:02:03", "2026-13-01T00:00:00",
    "2026-00-01T00:00:00", "2026-01-01T24:00:00", "2026-01-01T00:60:00", "2026-01-01T00:00:62",
    "\u0662\u0660\u0662\u0666-11-24T10:00:00", "2026-\uff11\uff11-24T10:00:00", "\ufeff2026-11-24T10:00:00",
    "1969-12-31T23:59:59", "1970-01-01T00:00:00", "", "T", "2026-11-24T10:00:00T",
    "2026-11-24T10:00:599",
]

SINCES = [0, 0.0, None, False, True, 1764000000, 1763978400.5, 1763978460, 1763978461, 1763978339,
          4102444800, -5, "", "1764000000", [], [1], {}, {"a": 1}]
DAYS = [14, 0, -5, 1, 60, 61, 100, 3.7, -0.5, 59.99, "7", " 7 ", "+3", "1_0", "_1", "1__0", "x",
        "\u0663", "", "1.5", None, True, False, [], {}, 10 ** 30, -(10 ** 30)]
EXES = ["Game.exe", "game.EXE", "  Game.exe  ", "asobideck.exe", "nvcontainer.exe",
        "Strategia2026.exe", "\u011eame.exe", "Game", "a/b.exe", "a|b.exe", "a\\b.exe", "a~b.exe",
        "x" * 120, "x" * 121, "", " ", None, 0, False, 5, True, ["Game.exe"], "a\u00b2.exe",
        "a\u0301.exe", "a\u203fb.exe", "(x)+.exe", "Game.exe\n", "\tGame.exe"]

MODULES = ["", "x.dll", "dxgi.dll", "DXGI.DLL", "C:\\Windows\\System32\\dxgi.dll", "C:/a/b/D3D9.dll",
           "d3d11.dll", "Game.exe", "C:\\G\\game.exe", "ReShade64.dll", "reshade32.addon32",
           "dlss5-feed.addon64", "dlss5-feed.addon32", "vklayer_feed64.dll", "dlss5-dx11-bridge.dll",
           "dlss5-bridge.dll", "renodx-dlss5.addon64", "standalone-dlssnr.addon64",
           "nvngx.dll", "NVNGX.DLL", "nvngx.dll_dlssnr.dll", "nvngx.dll.addon64", "nvngx_dlss.dll",
           "OptiScaler.dll", "RTX40MFG.dll", "mfgunlocker.dll", "ucrtbase.dll", "NTDLL.dll",
           "kernelbase.dll", "vcruntime140_1.dll", "msvcp140.dll", "libcef.dll", "dinput8.dll",
           "winmm.dll", "\u0130mage.dll", " spaced.dll ", "trail\\", "a\\b/c\\RENODX.dll",
           "dlss5.dll", "my-dlss5-thing.dll", "version.dll", "\u00e9\u00e8.dll"]
PROXIES = ["", "dxgi.dll", "DXGI.DLL", "d3d9.dll", "C:\\G\\dxgi.dll", "reshade64.dll", "x.dll",
           "ntdll.dll", "game.exe", "nvngx.dll"]
WRITTEN = [[], ["dxgi.dll"], ["C:\\G\\dinput8.dll", "C:/G/version.dll"], ["winmm.dll", "libcef.dll"],
           ["X.DLL", None, 5, True], ["kernelbase.dll"], ["", " "]]
WHENS = ["", "2026-11-24 10:00:00"]
CODES = ["", "0xC0000005"]


def _crash(d):
    return None if d is None else wincrash.Crash(**d)


def _layer_names() -> list[str]:
    names = []
    views = ((winreg.HKEY_CURRENT_USER, 0), (winreg.HKEY_LOCAL_MACHINE, winreg.KEY_WOW64_64KEY),
             (winreg.HKEY_LOCAL_MACHINE, winreg.KEY_WOW64_32KEY))
    for hive, view in views:
        try:
            with winreg.OpenKey(hive, wincrash.COMPAT_LAYERS, 0, winreg.KEY_READ | view) as k:
                i = 0
                while True:
                    try:
                        names.append(winreg.EnumValue(k, i)[0])
                    except OSError:
                        break
                    i += 1
        except OSError:
            pass
    return names


def py_answer(req: dict):
    op = req["op"]
    try:
        if op == "base":
            return {"ok": wincrash._base(req.get("name", ""))}
        if op == "made_by":
            return {"ok": wincrash.made_by(req.get("module", ""))}
        if op == "runs_as_admin":
            return {"ok": wincrash.runs_as_admin(req.get("flags"))}
        if op == "ours":
            c = _crash(req["crash"])
            return {"ok": None if c is None else c.ours(tuple(req.get("written") or ()))}
        if op == "ambiguous":
            c = _crash(req["crash"])
            return {"ok": None if c is None else c.ambiguous(req.get("proxy", ""))}
        if op == "describe":
            r = wincrash.describe(_crash(req["crash"]), req.get("proxy", ""),
                                  tuple(req.get("written") or ()))
            return {"ok": list(r) if r else None}
        if op == "script":
            seen = []
            old = wincrash._ps
            wincrash._ps = lambda s: (seen.append(s), "")[1]
            try:
                wincrash.last_crash("x.exe", within_days=req["days"])
            finally:
                wincrash._ps = old
            return {"ok": seen[0]}
        if op in ("last_crash_rec", "last_crash_live"):
            seen, raw = [], []
            old = wincrash._ps

            def fake(s):
                seen.append(s)
                if op == "last_crash_rec":
                    return req["out"]
                o = old(s)
                raw.append(o)
                return o
            wincrash._ps = fake
            try:
                kw = {"within_days": req["days"]} if "days" in req else {}
                c = wincrash.last_crash(req["exe"], req["since"], **kw)
            finally:
                wincrash._ps = old
            c = None if c is None else vars(c)
            if op == "last_crash_rec":
                return {"ok": {"crash": c, "script": seen[0] if seen else None}}
            return {"ok": {"crash": c, "raw": raw[0] if raw else None}}
        if op == "start_flags":
            return {"ok": wincrash.start_flags(req.get("path"))}
        if op == "elevated":
            return {"ok": wincrash.elevated()}
    except Exception as e:  # an uncaught exception is an answer
        return {"err": type(e).__name__}
    return {"err": f"unknown op {op}"}


def _cr(module, when="2026-11-24 10:00:00", code="0xC0000005", exe="Game.exe"):
    return {"when": when, "exe": exe, "module": module, "code": code, "provider": "Application Error"}


def requests(base: Path, games: list[Path]):
    # --- (b) parsing and wording ---
    for m in MODULES + EXES[:12]:
        yield {"op": "base", "name": m}
        yield {"op": "made_by", "module": m}
    for f in ["", "RUNASADMIN (per user)", "runasadmin", "HIGHDPIAWARE (all users)", None, 0, 5,
              True, "RunAsAdmin; WIN8RTM", "\u0131runasadm\u0131n", "RUNAS ADMIN"]:
        yield {"op": "runs_as_admin", "flags": f}
    for d in (7, 14, 60):
        yield {"op": "script", "days": d}
    for m in MODULES:
        for exe in ("Game.exe", "C:\\G\\Game.exe", "dxgi.dll"):
            for w in WRITTEN:
                yield {"op": "ours", "crash": _cr(m, exe=exe), "written": w}
            for p in PROXIES:
                yield {"op": "ambiguous", "crash": _cr(m, exe=exe), "proxy": p}
                for w in WRITTEN:
                    for when in WHENS:
                        for code in CODES:
                            yield {"op": "describe", "crash": _cr(m, when, code, exe),
                                   "proxy": p, "written": w}
    yield {"op": "describe", "crash": None, "proxy": "", "written": []}
    yield {"op": "ours", "crash": None, "written": []}

    hand = "\n".join(LINES)
    outs = [REAL, hand, REAL + hand, hand.replace("\n", "\r\n"), hand.replace("\n", "\r"),
            "\ufeff" + REAL, "", "\n\n\n", "x" * 5000, (REAL + hand + "\n") * 300,
            "\u2028".join(LINES), "\x1c".join(LINES)]
    dated = "\n".join(f"{d}|Application Error|Game.exe~1~2~x.dll~4~5~c0000005" for d in DATES)
    outs.append(dated)
    outs += LINES                       # each shape on its own, newest first
    for d in DATES:
        outs.append(f"{d}|Application Error|Game.exe~1~2~x.dll~4~5~c0000005\n"
                    "2026-11-01T00:00:00|Application Error|Game.exe~1~2~older.dll~4~5~c0000005")
    for out in outs:
        for exe in EXES:
            for since in (0, 1764000000, 1763978400.5, "1764000000", True):
                yield {"op": "last_crash_rec", "out": out, "exe": exe, "since": since}
    for since in SINCES:
        for out in [REAL, hand, dated] + outs[-len(DATES):]:
            yield {"op": "last_crash_rec", "out": out, "exe": "Game.exe", "since": since}
    for days in DAYS:
        for exe in ("Game.exe", "", "a/b"):
            yield {"op": "last_crash_rec", "out": hand, "exe": exe, "since": 0, "days": days}

    # --- (a) this machine, read-only ---
    yield {"op": "elevated"}
    names = _layer_names()
    for n in names:
        for v in (n, n.upper(), n.lower(), n + " "):
            yield {"op": "start_flags", "path": v}
    for v in ("", None, 0, "C:\\nope.exe", "x", 5):
        yield {"op": "start_flags", "path": v}
    if games:
        live = set()
        # names that are in this machine's log, and a few that are not
        seen = []
        old = wincrash._ps
        wincrash._ps = lambda s: (seen.append(old(s)), seen[-1])[1]
        try:
            wincrash.last_crash("probe-names.exe", within_days=60)
        finally:
            wincrash._ps = old
        for line in (seen[0] if seen else "").splitlines():
            parts = line.split("|", 2)
            if len(parts) == 3:
                live.add(parts[2].split("~")[0].strip())
        for exe in sorted(live)[:8] + ["nothing-here.exe", ""]:
            for since, days in ((0, 60), (1764000000, 14), (0, 3)):
                yield {"op": "last_crash_live", "exe": exe, "since": since, "days": days}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
# The twin of the port's fixes, applied to the INPUT so core/'s own parser
# answers: Application Hang lines dropped (wincrash-hang); with a numeric
# `since`, lines whose date does not parse dropped, and a `since` that is
# not a number read as no filter (wincrash-since).
import time as _time  # noqa: E402

_HANG = ("2026-11-24T08:00:00|Application Hang|Game.exe~1.0.0.0~1a2b~01d9~5000~"
         "C:\\G\\Game.exe~abc~~~")
_CRASH = "2026-11-23T08:00:00|Application Error|Game.exe~1~2~ReShade64.dll~4~5~c0000005"


def _keep(out, since, hang):
    kept = []
    for line in out.splitlines():
        parts = line.strip().split("|", 2)
        if len(parts) == 3:
            if hang and parts[1] == "Application Hang":
                continue
            if not hang and since:
                try:
                    _time.strptime(parts[0], "%Y-%m-%dT%H:%M:%S")
                except ValueError:
                    continue
        kept.append(line)
    return "\n".join(kept)


_LIVE = {}


def py_fixed(req):
    op = req.get("op")
    if op == "last_crash_live":
        key = repr(sorted(req.items()))
        if key not in _LIVE:          # one PowerShell run per question
            _LIVE[key] = py_answer(req)
        live = _LIVE[key]
        if "ok" not in live or not live["ok"]["raw"]:
            return None
        a = py_fixed(dict(req, op="last_crash_rec", out=live["ok"]["raw"]))
        if a is None or "ok" not in a["ans"]:
            return None
        return {"id": a["id"], "ans": {"ok": {"crash": a["ans"]["ok"]["crash"],
                                              "raw": live["ok"]["raw"]}}}
    if op != "last_crash_rec" or not isinstance(req.get("out"), str):
        return None
    orig = py_answer(req)
    since = req.get("since")
    numeric = isinstance(since, (int, float))
    r1 = dict(req, out=_keep(req["out"], since, True))
    a1 = py_answer(r1)
    r2 = dict(r1, since=since if numeric else 0)
    if numeric:
        r2["out"] = _keep(r1["out"], since, False)
    return {"id": "wincrash-hang" if a1 != orig else "wincrash-since", "ans": py_answer(r2)}


def FIXED(base):
    script = py_answer({"op": "script", "days": 14})["ok"]
    hang = {"when": "2026-11-24 08:00:00", "exe": "Game.exe", "module": "C:\\G\\Game.exe",
            "code": "", "provider": "Application Hang"}
    real = {"when": "2026-11-23 08:00:00", "exe": "Game.exe", "module": "ReShade64.dll",
            "code": "0xC0000005", "provider": "Application Error"}
    junk = "yesterday|Application Error|Game.exe~1~2~old.dll~4~5~c0000005"
    return [
        # a newer hang hid the real crash and read as "its own code"
        {"id": "wincrash-hang", "req": {"op": "last_crash_rec", "out": _HANG + "\n" + _CRASH,
                                       "exe": "Game.exe", "since": 0},
         "py": {"ok": {"crash": hang, "script": script}},
         "rs": {"ok": {"crash": real, "script": script}}},
        # an unreadable date passed the install-time filter
        {"id": "wincrash-since", "req": {"op": "last_crash_rec", "out": junk, "exe": "Game.exe",
                                        "since": 1764000000},
         "py": {"ok": {"crash": {"when": "yesterday", "exe": "Game.exe", "module": "old.dll",
                                 "code": "0xC0000005", "provider": "Application Error"},
                       "script": script}},
         "rs": {"ok": {"crash": None, "script": script}}},
        {"id": "wincrash-since", "req": {"op": "last_crash_rec", "out": _CRASH, "exe": "Game.exe",
                                        "since": "1764000000"},
         "py": {"err": "TypeError"},
         "rs": {"ok": {"crash": real, "script": script}}},
    ]
