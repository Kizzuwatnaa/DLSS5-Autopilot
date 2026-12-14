r"""core/reshade_ini.py against the port: the ini reader and writer, the
comma lists, every function that edits ReShade.ini / ReShadePreset.ini,
and the overlay key read back from the settings.

ReShade reads these files itself, so the writers are compared on the bytes
they leave on disk (CRLF and all), not on what they parse back to. Each
writer runs on its side's own copy of the files (<dir>\py, <dir>\rs).
"""
from __future__ import annotations

import json
import os
from pathlib import Path

from core import prefs
from core import reshade_ini as ri

from . import touch
from .prefs import listing, set_attrs, err


def _sections(ini):
    return [[n, [list(e) for e in kv]] for n, kv in ini.sections]


def _state(s):
    if not s:
        return {}
    return {"switch": s["switch"], "keys": [list(x) for x in s["keys"].items()],
            "overlay_seen": s["overlay_seen"]}


def _call(name: str, side: Path, req: dict):
    if name == "write_reshade_ini":
        return ri.write_reshade_ini(side, req.get("provider", 3))
    if name == "set_overlay_key":
        return ri.set_overlay_key(side, req.get("vk", 0))
    if name == "carry_over":
        others = [o.replace("$self", str(side)) for o in req.get("others", [])]
        r = ri.carry_over(side, others)
        return str(r) if r else None
    if name in ("write_addon_only_ini", "write_shader_paths", "enable_dlss5_addon"):
        return getattr(ri, name)(side)
    if name == "addon_state":
        return _state(ri.addon_state(side))
    if name == "enable_renodx_dlss_nr":
        return ri.enable_renodx_dlss_nr(side, req.get("exe", ""))
    if name == "enable_uplift_start":
        return ri.enable_uplift_start(side)
    if name == "set_nr_switch":
        return ri.set_nr_switch(side, req.get("addon", ""), bool(req.get("on")), req.get("exe", ""))
    if name == "write_look":
        return ri.write_look(side, req.get("look"))
    if name == "write_preset":
        return ri.write_preset(side, req.get("provider", 3))
    if name == "write_highlight_protect":
        return ri.write_highlight_protect(side, bool(req.get("on")), req.get("dials"))
    if name == "provider_in_preset":
        v = ri.provider_in_preset(side)
        return None if v is None else str(v)
    if name == "remove_our_techniques":
        return ri.remove_our_techniques(side, req.get("provider"))
    if name == "overlay_key_name":
        saved = prefs.FILE
        prefs.FILE = side / "settings.json"
        prefs._good.clear()
        try:
            return ri.overlay_key_name(req.get("default", "Home"))
        finally:
            prefs.FILE = saved
            prefs._good.clear()
    if name == "load":
        ini = ri.Ini.load(side / "ReShade.ini")
        return {"sections": _sections(ini), "dump": ini.dump()}
    raise KeyError(name)


def _wrap(f):
    try:
        return {"ok": f()}
    except Exception as e:
        return err(e)


def py_answer(req: dict):
    op = req["op"]
    if op == "parse":
        ini = ri.Ini.parse(req["text"])
        return {"ok": {"sections": _sections(ini), "dump": ini.dump()}}
    if op == "ini_ops":
        ini = ri.Ini.parse(req["text"])
        out = []
        for o in req["ops"]:
            if o[0] == "get":
                out.append(ini.get(o[1], o[2]))
            elif o[0] == "set":
                out.append(ini.set(o[1], o[2], o[3]))
            elif o[0] == "set_default":
                out.append(ini.set_default(o[1], o[2], o[3]))
            elif o[0] == "index":
                out.append(ini._index(o[1]))
        return {"ok": {"results": out, "sections": _sections(ini), "dump": ini.dump()}}
    if op == "split_list":
        return {"ok": ri.split_list(req["raw"])}
    if op == "join_list":
        return {"ok": ri.join_list(req["items"])}
    if op == "ensure_define":
        return {"ok": ri._ensure_define(req["raw"], req["define"])}
    if op == "starts_off":
        return {"ok": ri.starts_off(req["exe"])}
    if op == "read":
        d = Path(req["path"])
        c = req["call"]
        if c == "addon_state":
            return {"ok": _state(ri.addon_state(d))}
        if c == "provider_in_preset":
            return _wrap(lambda: (lambda v: None if v is None else str(v))(ri.provider_in_preset(d)))
        name = "ReShade.ini" if c == "load" else "ReShadePreset.ini"
        ini = ri.Ini.load(d / name)
        return {"ok": {"sections": _sections(ini), "dump": ini.dump()}}
    if op == "side":
        side = Path(req["dir"]) / "py"
        side.mkdir(parents=True, exist_ok=True)
        for m in req.get("mkdirs", []):
            (side / m).mkdir(parents=True, exist_ok=True)
        for name, hx in req.get("files", {}).items():
            try:
                touch(side / name, bytes.fromhex(hx))
            except OSError:
                pass
        for name, t in req.get("mtimes", {}).items():
            try:
                os.utime(side / name, (t, t))
            except OSError:
                pass
        for n in req.get("ro", []):
            set_attrs(side / n, ro=True)
        for n in req.get("hidden", []):
            set_attrs(side / n, hidden=True)
        result = _wrap(lambda: _call(req["call"], side, req))
        return {"ok": {"result": result, "files": listing(side)}}
    return {"err": f"unknown op {op}"}


# ------------------------------------------------------------- fixtures

SWITCH_INIS = [
    "[renodx-dlss]\r\nDirectNeuralRenderingHookStage=2\r\nother=1\r\n[RenoDX.DLSS5]\r\nneuraluplift=0\r\n"
    "[uplift]\r\nstartenabled=3\r\n",
    "[RENODX-DLSS]\ndirectneuralrenderinghookstage=0\ndirectneuralrenderinglocaltonestrength=0.3\n",
    "[Uplift]\nStartEnabled=\n[RENODX-DLSS]\n",
    "﻿; c\nroot=1\n",
    "",
]
LOOKS = [
    {"LocalToneStrength": 80, "SkinStructureStrength": 150, "AutoMask": 1},
    {},
    {"LocalToneStrength": -5, "SkinStructureStrength": 0, "AutoMask": 0},
    {"LocalToneStrength": True, "AutoMask": True, "SkinStructureStrength": False},
    {"AutoMask": False, "SkinStructureStrength": 100},
    {"LocalToneStrength": 0.5, "SkinStructureStrength": "50", "AutoMask": "1"},
    {"GlobalToneStrength": 50, "Bogus": 1},
    {"localtonestrength": 50},
    [], 5, None, "x",
    {"AutoMask": 7, "LocalToneStrength": 99, "SkinStructureStrength": 1},
    {"LocalToneStrength": 10 ** 12, "AutoMask": -1, "SkinStructureStrength": 7},
    {"AutoMask": 1.0, "LocalToneStrength": None, "SkinStructureStrength": [50]},
]

INIS = [
    "",
    "; only a comment\n# another\n",
    "[GENERAL]\r\nEffectSearchPaths=.\\custom\\**\r\nPresetPath=.\\Mine.ini\r\n\r\n[INPUT]\r\nKeyOverlay=36,0,0,0\r\nKeyScreenshot=44,0,0,0\r\n",
    "\ufeff\ufeff[general]\nPreprocessorDefinitions=FOO=1,DLSS5_MV_PROVIDER=4,BAR,,BAZ\n[ADDON]\nAddonPath=.\\addons\\\nOverlayCollapsed=1\n",
    "root=1\n[GENERAL]\nA=1\n[general]\nA=2\na=3\n[]\nback=root\n[ Spaced ]\n x = y = z \n=novalue\nnokey\n[OVERLAY]\nTutorialProgress=4\n",
    "[RenoDX.DLSS5]\nNeuralUplift=0\nOther=x\nneuraluplift=1\nOther=y\n[ADDON]\noverlaycollapsed=\n",
    "[renodx.dlss5]\nFoo=1\n[Addon]\nOverlayCollapsed=0\n[STYLE]\nFontSize=15\n",
    "[RENODX-DLSS]\nNeuralRenderingEnabled=0\nDirectNeuralRenderingHookStage=\n",
    "[RENODX-DLSS]\nDirectNeuralRenderingHookStage=2\n",
    "[Uplift]\nEnabled=1\nStartEnabled=0\n",
    "[uplift]\nStartEnabled=\nEnabled=0\n[Uplift]\nstartenabled=1\n",
    "[INPUT]\x85KeyOverlay=45\u2028[STYLE]\x1cColor=1\x0bA=\x1c\x1db\x1e\rlone=cr\r\n\t[TAB]\t\nk\t=\tv\t\n",
    "[\u00d6zel]\n\u00c7=\u00fc\n[\u0130NPUT]\nKey=1\n[input]\nk=2\n[STRASSE]\nx=1\n[stra\u00dfe]\ny=2\n",
    "[GENERAL]\n[ADDON]\n[INPUT]\n",
    "[GENERAL]\nPreprocessorDefinitions=\n[ADDON]\nAddonPath=\n",
    "[",
    "]\n[x\n[y]]\n[[z]]\nq=1\n",
    "\n".join(f"[S{i}]\nk{i}=v{i}" for i in range(3000)),
]

PRESETS = [
    "",
    "Techniques=SMAA@SMAA.fx,Lumenite_Kernel@lumenite_Kernel.fx\nTechniqueSorting=SMAA@SMAA.fx\n",
    "Techniques=DLSS5_Feed@DLSS5_Feed.fx,Lumenite_Kernel@lumenite_Kernel.fx,vort_MotionEffects@vort_Motion.fx,Mine@a,,b.fx,,,,\n"
    "TechniqueSorting=Lumenite_QuantMotion@lumenite_QuantMotion.fx,DLSS5_Feed_Debug@DLSS5_Feed.fx,DLSS5_Feed_Restore@DLSS5_Feed.fx\n"
    "PreprocessorDefinitions=DLSS5_MV_PROVIDER=2,X=1\n",
    "PreprocessorDefinitions=DLSS5_MV_PROVIDER = 4\n[DLSS5_Feed.fx]\nPreprocessorDefinitions=DLSS5_MV_PROVIDER=5\n",
    "[dlss5_feed.FX]\nPreprocessorDefinitions=\n",
    "[DLSS5_Feed.fx]\nPreprocessorDefinitions=FOO=1\n",
    "PreprocessorDefinitions=DLSS5_MV_PROVIDER\x1c=\u3000\u0664\u0663\n",
    "PreprocessorDefinitions=DLSS5_MV_PROVIDER=" + "9" * 40 + "\n",
    "PreprocessorDefinitions=DLSS5_MV_PROVIDER=" + "9" * 5000 + "\n",
    "PreprocessorDefinitions=DLSS5_MV_PROVIDER=x,DLSS5_MV_PROVIDER=007\n",
    "Techniques=,,,\nTechniqueSorting=\n",
    "Techniques=DLSS5_Feed@DLSS5_Feed.fx\n",
    "Techniques=vort_MotionEffects@vort_Motion.fx,Lumenite_QuantMotion@lumenite_QuantMotion.fx,DLSS5_Feed@DLSS5_Feed.fx\n",
    "; comment\nKey=Value\n[Section]\nTechniques=not root\n",
    "techniques=lower@case.fx,DLSS5_Feed@DLSS5_Feed.fx\n",
    # 3.0 highlight protect: already in, in the wrong places, its own section
    "Techniques=X@x.fx,DLSS5_HighlightProtect@DLSS5_HighlightProtect.fx,DLSS5_Feed@DLSS5_Feed.fx,"
    "DLSS5_Feed_Debug@DLSS5_Feed.fx,Y@y.fx\n"
    "TechniqueSorting=DLSS5_HighlightProtect_Before@DLSS5_HighlightProtect.fx,DLSS5_Feed_Restore@DLSS5_Feed.fx\n"
    "[dlss5_highlightprotect.FX]\nHP_UseBefore=0\nhp_strength=0.30\n",
    "Techniques=Bridge@b.fx,DLSS5_HighlightProtect@DLSS5_HighlightProtect.fx\n"
    "[DLSS5_HighlightProtect.fx]\nHP_UseBefore=0\nHP_Strength=0.50\nHP_Threshold=0.80\n",
]
HP_DIALS = [None, {}, {"strength": 30, "threshold": 90}, {"strength": True, "threshold": 200},
            {"strength": -4, "threshold": 10}, {"strength": "50", "threshold": 0.7}, {"strength": 10 ** 12},
            {"threshold": 98, "Strength": 5}, [], 5, {"strength": 50, "threshold": 80}]

RAW_FILES = [
    b"[INPUT]\r\nKeyOverlay=36,0,0,0\r\n\xff\xfe junk \xc3\r\n[STYLE]\r\nA=\xed\xa0\x80\r\n",
    "[INPUT]\r\nKeyOverlay=36\r\n".encode("utf-16"),
    b"\xef\xbb\xbf[INPUT]\nKeyOverlay=1\n",
    b"[INPUT]\x00\nK=\x00v\n",
]


def _hex(t):
    return (t.encode("utf-8") if isinstance(t, str) else t).hex()


def carry_sources(base: Path) -> list[str]:
    """Shared, never-written ReShade.ini folders for carry_over."""
    t = 1_700_000_000
    srcs = [
        ("A", "[INPUT]\nKeyOverlay=45,0,0,0\nKeyScreenshot=44,0,0,0\n[GENERAL]\nX=1\n", t + 10),
        ("B", "[OVERLAY]\nTutorialProgress=4\nShowFPS=1\n[style]\nFontSize=20\n", t + 20),
        ("C", "[GENERAL]\nonly=general\n", t + 30),
        ("Btie", "[input]\nKeyEffects=1\n", t + 20),
        ("btie2", "[INPUT]\nKeyEffects=2\n", t + 20),
        ("E", "", t + 40),
        ("U\u00f6", "[Input]\nKeyOverlay=999\n[OVERLAY]\nX=\u00e7\n", t + 5),
    ]
    out = {}
    for name, text, m in srcs:
        p = touch(base / "carry" / name / "ReShade.ini", text)
        os.utime(p, (m, m))
        out[name] = str(base / "carry" / name)
    (base / "carry" / "D").mkdir(parents=True, exist_ok=True)
    out["D"] = str(base / "carry" / "D")
    return out


def requests(base: Path, games: list[Path]):
    n = [0]

    def side(call, files=None, **kw):
        n[0] += 1
        return dict(op="side", dir=str(base / f"q{n[0]:05d}"), call=call,
                    files={k: _hex(v) for k, v in (files or {}).items()}, **kw)

    texts = INIS + PRESETS
    for t in texts:
        yield {"op": "parse", "text": t}
    for t in INIS[:12]:
        yield {"op": "ini_ops", "text": t, "ops": [
            ["get", "general", "a"], ["get", "", "root"], ["get", "GENERAL", "missing"], ["get", "nosec", "x"],
            ["set", "general", "A", "new"], ["set", "NEW", "Key", "v"], ["set", "new", "KEY", "v2"],
            ["set_default", "General", "a", "no"], ["set_default", "Other", "z", "1"], ["index", ""],
            ["index", "input"], ["set", "", "root2", "r"], ["get", "\u0130nput", "key"], ["get", "stra\u00dfe", "y"]]}
    for raw in ("", ",", ",,", "a,b", "a,,b", "a,,,b", "a,,,,b", ",a,", "a,", ",,a", "a b , c", "\u00e7,,\u00f6,x",
                "DLSS5_MV_PROVIDER=3,FOO", ",,,,", "a,,"):
        yield {"op": "split_list", "raw": raw}
        yield {"op": "ensure_define", "raw": raw, "define": "DLSS5_MV_PROVIDER=4"}
        yield {"op": "ensure_define", "raw": raw, "define": "a"}
    for items in ([], [""], ["a"], ["a,b", "c"], [",", ",,"], ["x", "", "y"]):
        yield {"op": "join_list", "items": items}
    for exe in ("Mafia II Definitive Edition.exe", "  MAFIA II DEFINITIVE EDITION.EXE\t", "mafia ii definitive edition",
                "", "other.exe", "\u0130"):
        yield {"op": "starts_off", "exe": exe}

    # writers on every ini text, plus raw bytes
    ini_files = [{"ReShade.ini": t} for t in INIS] + [{"ReShade.ini": b} for b in RAW_FILES] + [{}]
    for files in ini_files:
        for prov in (3, 0, 2, 5, 99, -1):
            yield side("write_reshade_ini", files, provider=prov)
        for vk in (0, 0x24, 999, -3):
            yield side("set_overlay_key", files, vk=vk)
        for c in ("write_addon_only_ini", "write_shader_paths", "addon_state", "enable_dlss5_addon", "load",
                  "enable_uplift_start"):
            yield side(c, files)
        for exe in ("Mafia II Definitive Edition.exe", "game.exe", ""):
            yield side("enable_renodx_dlss_nr", files, exe=exe)
        for addon in ("renodx-dlss5", "renodx-sf", "uplift"):
            for on in (False, True):
                for exe in ("Mafia II Definitive Edition.exe", "game.exe"):
                    yield side("set_nr_switch", files, addon=addon, on=on, exe=exe)
        for look in LOOKS[:4]:
            yield side("write_look", files, look=look)
    # 3.0 wave B: the switches and the look over sections in other cases
    for text in SWITCH_INIS:
        files = {"ReShade.ini": text}
        for addon in ("renodx-dlss5", "renodx-sf", "uplift", "bogus", ""):
            for on in (False, True):
                for exe in ("Mafia II Definitive Edition.exe", "game.exe", ""):
                    yield side("set_nr_switch", files, addon=addon, on=on, exe=exe)
        for look in LOOKS:
            yield side("write_look", files, look=look)
    for kw in (dict(mkdirs=["ReShade.ini"]), dict(ro=["ReShade.ini"])):
        files = {} if "mkdirs" in kw else {"ReShade.ini": SWITCH_INIS[0]}
        yield side("set_nr_switch", files, addon="renodx-sf", on=True, exe="game.exe", **kw)
        yield side("write_look", files, look=LOOKS[0], **kw)
    # the file is a folder, read-only, hidden; the folder is missing
    for kw in (dict(mkdirs=["ReShade.ini"]), dict(ro=["ReShade.ini"]), dict(hidden=["ReShade.ini"])):
        files = {} if "mkdirs" in kw else {"ReShade.ini": INIS[2]}
        for c in ("write_reshade_ini", "write_shader_paths", "enable_dlss5_addon", "addon_state", "load",
                  "enable_uplift_start"):
            yield side(c, files, **kw)
        yield side("set_overlay_key", files, vk=0x2D, **kw)
        yield side("enable_renodx_dlss_nr", files, exe="Mafia II Definitive Edition.exe", **kw)
    for c in ("write_preset", "remove_our_techniques"):
        for kw in (dict(mkdirs=["ReShadePreset.ini"]), dict(ro=["ReShadePreset.ini"])):
            files = {} if "mkdirs" in kw else {"ReShadePreset.ini": PRESETS[2]}
            yield side(c, files, provider=3, **kw)

    # presets
    preset_files = [{"ReShadePreset.ini": t} for t in PRESETS] + [{}] + [{"ReShadePreset.ini": RAW_FILES[0]}]
    for files in preset_files:
        for prov in (3, 4, 0, 1, 2, 5, 99):
            yield side("write_preset", files, provider=prov)
        for prov in (None, 3, 4, 0, 1, 2, 5, 99):
            yield side("remove_our_techniques", files, provider=prov)
        yield side("provider_in_preset", files)
        for on in (True, False):
            for dials in HP_DIALS:
                yield side("write_highlight_protect", files, on=on, dials=dials)
    for kw in (dict(mkdirs=["ReShadePreset.ini"]), dict(ro=["ReShadePreset.ini"])):
        files = {} if "mkdirs" in kw else {"ReShadePreset.ini": PRESETS[2]}
        for on in (True, False):
            yield side("write_highlight_protect", files, on=on, dials=HP_DIALS[2], **kw)

    # carry_over
    srcs = carry_sources(base)
    every = [srcs[k] for k in ("A", "B", "C", "Btie", "btie2", "D", "E", "U\u00f6")]
    for files in ({}, {"ReShade.ini": INIS[2]}, {"ReShade.ini": INIS[6]}, {"ReShade.ini": RAW_FILES[1]}):
        for others in ([], every, every[::-1], ["$self"] + every, [srcs["A"], srcs["A"].upper(), srcs["A"] + "\\"],
                       [srcs["C"], srcs["D"], srcs["E"]], [srcs["Btie"], srcs["btie2"], srcs["B"]],
                       [srcs["btie2"], srcs["B"], srcs["Btie"]], [str(base / "nowhere"), srcs["U\u00f6"]],
                       [srcs["A"].replace("\\", "/") + "/./"]):
            yield side("carry_over", files, others=others)
    yield side("carry_over", {"ReShade.ini": INIS[2]}, others=every, ro=["ReShade.ini"])

    # the overlay key out of the settings
    for v in ("missing", 0, 36, 45, 0x91, "36", " 0x24", "45 ", " +36 ", "3_6", "\u0663\u0666", 1.9, 36.0, -5, -0x1F,
              255, 4096, True, False, [], [1], {}, {"a": 1}, None, "", 0.0, -0.4,
              "NaN", "Infinity", "1e400", "123456789012345678901234567890", "9" * 5000):
        if v == "missing":
            s = "{}"
        elif v in ("NaN", "Infinity", "1e400", "123456789012345678901234567890") or (isinstance(v, str) and len(v) > 100):
            s = '{"overlay_key": %s}' % v
        else:
            s = json.dumps({"overlay_key": v})
        for dflt in ("Home", "Insert"):
            yield side("overlay_key_name", {"settings.json": s}, default=dflt)
    yield side("overlay_key_name", {"settings.json": "{bad"}, default="Home")
    yield side("overlay_key_name", {"settings.json": "[1]"}, default="Home")

    # this machine's game folders: read as they are, and the writers on copies
    for g in games:
        for c in ("addon_state", "provider_in_preset", "load", "load_preset"):
            yield {"op": "read", "path": str(g), "call": c}
        files = {}
        for name in ("ReShade.ini", "ReShadePreset.ini"):
            try:
                if (g / name).is_file() and (g / name).stat().st_size < 2_000_000:
                    files[name] = (g / name).read_bytes()
            except OSError:
                pass
        if not files:
            continue
        for c in ("write_reshade_ini", "write_shader_paths", "enable_dlss5_addon", "addon_state"):
            yield side(c, files)
        yield side("set_overlay_key", files, vk=0x2D)
        yield side("write_preset", files, provider=3)
        yield side("remove_our_techniques", files, provider=None)
        yield side("remove_our_techniques", files, provider=2)
        yield side("carry_over", files, others=every)


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
# reshade-key: fixed in core/ as well (2026-12-13), so the overlay_key
# questions are plain equal questions now; the twin is kept for the record.
def _key_name_fixed(default="Home"):
    """reshade-key: core/'s overlay_key_name with OverflowError caught and a
    code outside 1-254 read as the route's own key."""
    try:
        vk = int(prefs.get("overlay_key") or 0)
    except (TypeError, ValueError, OverflowError):
        vk = 0
    if not 1 <= vk <= 0xFE:
        return default
    for name, code in ri.OVERLAY_KEYS.items():
        if code == vk:
            return name
    return f"0x{vk:02X}"


def py_fixed(req):
    return None


def _py_fixed_reshade_key(req):
    if req.get("op") != "side":
        return None
    c = req.get("call")
    if c == "set_overlay_key":
        vk = req.get("vk", 0)
        if isinstance(vk, int) and vk and not 1 <= vk <= 0xFE:
            return {"id": "reshade-key", "ans": py_answer(dict(req, vk=0))}
        return None
    if c == "overlay_key_name":
        old = ri.overlay_key_name
        ri.overlay_key_name = _key_name_fixed
        try:
            return {"id": "reshade-key", "ans": py_answer(req)}
        finally:
            ri.overlay_key_name = old
    return None


def FIXED(base):
    return []


def _fixed_reshade_key(base):
    def q(n, s, d):
        return dict(op="side", dir=str(base / f"fix{n}"), call="overlay_key_name",
                    files={"settings.json": s.encode().hex()}, default=d)
    def a(s, r):
        return {"ok": {"result": r, "files": [["settings.json", s.encode().hex()]]}}
    s1, s2 = '{"overlay_key": 1e400}', '{"overlay_key": -5}'
    return [
        {"id": "reshade-key", "req": q(1, s1, "Home"),
         "py": a(s1, {"err": "OverflowError"}), "rs": a(s1, {"ok": "Home"})},
        {"id": "reshade-key", "req": q(2, s2, "Insert"),
         "py": a(s2, {"ok": "0x-5"}), "rs": a(s2, {"ok": "Insert"})},
    ]
