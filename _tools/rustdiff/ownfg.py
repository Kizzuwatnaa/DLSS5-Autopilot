r"""core/ownfg.py against the port: which project picked files are, the
store's replace-aside dance, 'forget them', the refusal asked before the
first write, and taking the files back out.

A question with "dir" runs in its own side folder (games.side): the files
are laid out there, prefs.FILE points at {side}\app\settings.json, and the
answer is every step's result plus every byte left in the folder. The
game folders on this machine are only read: refusal against a scratch
store holding every recipe's files.
"""
from __future__ import annotations

import json
import struct
from pathlib import Path

from core import ownfg, prefs

from . import make_pe
from .games import side

U = "\u00f6zel \u0130\u015f"          # a non-ASCII folder name


def _err(e: BaseException) -> dict:
    return {"err": type(e).__name__, "msg": str(e)}


def _r(fn):
    try:
        return {"ok": fn()}
    except Exception as e:      # an uncaught exception is an answer too
        return _err(e)


def _step(s: dict):
    op, key = s["op"], s.get("key", "")
    if op == "store_dir":
        return {"ok": str(ownfg.store_dir(key))}
    if op == "dests":
        return {"ok": ownfg.dests(key)}
    if op == "label":
        return {"ok": ownfg.label(key)}
    if op == "stored":
        return _r(lambda: [[k, str(v)] for k, v in ownfg.stored(key).items()])
    if op == "available":
        return _r(ownfg.available)
    if op == "identify":
        def f():
            k, files = ownfg.identify(s["picked"])
            return [k, [[a, str(b)] for a, b in files.items()]]
        return _r(f)
    if op == "store":
        return _r(lambda: str(ownfg.store(key, {a: Path(b) for a, b in s["files"]})))
    if op == "forgotten":
        return {"ok": ownfg.forgotten(key)}
    if op == "forget":
        ownfg.forget(key)
        return {"ok": None}
    if op == "recorded":
        return _r(lambda: list(ownfg.recorded(s.get("man"))))
    if op == "refusal":
        names = s.get("optis")
        isopt = None
        if names is not None:
            low = {n.lower() for n in names}
            isopt = lambda p: p.name.lower() in low   # noqa: E731
        return _r(lambda: ownfg.refusal(Path(s["root"]), key, s.get("opti_proxy", ""), s.get("man"),
                                        bool(s.get("route_changes")), isopt))
    if op == "remove_leftovers":
        lines: list[str] = []
        try:
            gone = ownfg.remove_leftovers(Path(s["root"]), s.get("man"), s.get("keep_key", ""),
                                          lambda m: lines.append(str(m)))
            return {"ok": [gone, lines]}
        except Exception as e:
            return {**_err(e), "log": lines}
    if op == "settings":
        try:
            return {"ok": prefs.FILE.read_bytes().decode("utf-8", "replace")}
        except OSError:
            return {"ok": None}
    return {"err": f"unknown step {op}"}


def py_answer(req: dict):
    if req["op"] == "consts":
        return {"ok": {
            "recipes": [{"key": r.key, "label": r.label, "files": [list(f) for f in r.files],
                         "markers": [m.decode() for m in r.markers], "names": list(r.names),
                         "tip": r.tip} for r in ownfg.RECIPES.values()],
            "alts": list(ownfg.SM86_ALTERNATIVES), "store": ownfg.STORE,
            "untried": ownfg.UNTRIED, "forgotten": ownfg.FORGOTTEN}}
    saved = prefs.FILE
    try:
        if "dir" not in req:
            if req.get("prefs"):
                prefs.FILE = Path(req["prefs"])
            prefs._good.clear()
            return {"ok": [_step(s) for s in req["steps"]]}
        with side(req) as (r, box):
            prefs.FILE = Path(r["prefs"]) if r.get("prefs") else Path(r["dir"]) / "py" / "app" / "settings.json"
            prefs._good.clear()
            box["a"] = [_step(s) for s in r["steps"]]
        return box["out"]
    finally:
        prefs.FILE = saved
        prefs._good.clear()


# ---------------------------------------------------------------- fixtures

def _dll(base: Path, name: str, bits=64, dll=True, blob=b"", pad=0) -> bytes:
    p = make_pe(base / "_pe" / name, bits=bits, blob=blob, pad=pad)
    b = bytearray(p.read_bytes())
    if dll:
        off = struct.unpack_from("<I", b, 0x3C)[0]
        ch = struct.unpack_from("<H", b, off + 22)[0]
        struct.pack_into("<H", b, off + 22, ch | 0x2000)
    return bytes(b)


def requests(base: Path, games: list[Path]):
    yield {"op": "consts"}
    sm86 = _dll(base, "a.dll", blob=b"...DLSSG_SM86 proxy...")
    sm86w = _dll(base, "b.dll", blob="dlssg_for_sm86".encode("utf-16-le"))
    enab = _dll(base, "c.dll", blob=b"built by DLSS Enabler")
    plain = _dll(base, "d.dll", blob=b"nothing to see")
    x86 = _dll(base, "e.dll", bits=32, blob=b"dlssg_sm86")
    exe = _dll(base, "f.exe", dll=False, blob=b"dlssg_sm86")
    lfanew = bytearray(sm86[:0x40])
    struct.pack_into("<I", lfanew, 0x3C, 0x7FFFFFF0)
    hostile = {"empty": b"", "mz": b"MZ", "head": sm86[:0x40], "far": bytes(lfanew),
               "cut": sm86[:0x50], "nomz": b"ZM" + sm86[2:]}
    ini = b"[dlssg]\r\nmode=1\r\n"
    H = lambda b: b.hex()   # noqa: E731
    dir_ = str(base / "q")

    def ask(files, steps, attrs=None, prefs_text=None):
        files = list(files)
        if prefs_text is not None:
            files.append(["app/settings.json", "TEXT:" + prefs_text])
        return {"op": "steps", "dir": dir_, "files": files, "attrs": attrs or [], "steps": steps}

    S = "{side}"
    # ---- identify
    cases = [
        ([], []), ([], [""]), ([], ["", ""]),
        ([["dl/version.dll", H(sm86)], ["dl/dlssg_sm86.ini", H(ini)]], [S + "\\dl\\version.dll"]),
        ([["dl/version.dll", H(sm86)]], [S + "\\dl\\version.dll"]),
        ([["dl/version.dll", H(sm86)], ["dl/dlssg_sm86.ini", H(ini)]], [S + "\\dl\\dlssg_sm86.ini"]),
        ([["dl/dlssg_sm86.ini", H(ini)]], [S + "\\dl\\dlssg_sm86.ini"]),
        ([["dl/VERSION.DLL", H(sm86w)], ["dl/DLSSG_SM86.INI", H(ini)]], [S + "\\dl\\DLSSG_SM86.INI"]),
        ([["dl/VERSION.DLL", H(sm86w)], ["dl/DLSSG_SM86.INI", H(ini)]], [S + "/dl/VERSION.DLL"]),
        ([["a/version.dll", H(sm86)], ["b/dlssg_sm86.ini", H(ini)]],
         [S + "\\a\\version.dll", S + "\\b\\dlssg_sm86.ini"]),
        ([["a/version.dll", H(sm86)], ["b/dlssg_sm86.ini", H(ini)]],
         [S + "\\b\\dlssg_sm86.ini", S + "\\a\\version.dll"]),
        ([["dl/notes.txt", "TEXT:x"]], [S + "\\dl\\notes.txt"]),
        ([], [S + "\\dl\\missing.dll"]),
        ([["dl/x.dll/", ""]], [S + "\\dl\\x.dll"]),
        ([["dl/.dll", H(sm86)], ["dl/dlssg_sm86.ini", H(ini)]], [S + "\\dl\\.dll"]),
        ([["dl/version.dll.", H(sm86)]], [S + "\\dl\\version.dll."]),
        ([["dl/Version (1).dll", H(sm86)], ["dl/dlssg_sm86.ini", H(ini)]], [S + "\\dl\\Version (1).dll"]),
        ([["dl/dinput8.dll", H(sm86)], ["dl/dlssg_sm86.ini", H(ini)]], [S + "\\dl\\dinput8.dll"]),
        ([["dl/plain.dll", H(plain)], ["dl/dlssg_sm86.ini", H(ini)]], [S + "\\dl\\plain.dll"]),
        ([["dl/plain.dll", H(plain)]], [S + "\\dl\\plain.dll"]),
        ([["dl/version.dll", H(enab)]], [S + "\\dl\\version.dll"]),
        ([["dl/version.dll", H(enab)], ["dl/dlssg_sm86.ini", H(ini)]], [S + "\\dl\\version.dll"]),
        ([["dl/DLSS-Enabler-Headless.dll", H(plain)]], [S + "\\dl\\DLSS-Enabler-Headless.dll"]),
        ([["dl/x.dll", H(x86)]], [S + "\\dl\\x.dll"]),
        ([["dl/x.dll", H(exe)]], [S + "\\dl\\x.dll"]),
        ([["dl/version.dll", H(sm86)], ["dl/dlssg_sm86.ini/", ""]], [S + "\\dl\\version.dll"]),
        ([["dl/" + U + "/version.dll", H(sm86)], ["dl/" + U + "/dlssg_sm86.ini", H(ini)]],
         [S + "\\dl\\" + U + "\\version.dll"]),
        ([["dl/version.dll", H(sm86)], ["dl/plain.dll", H(enab)], ["dl/dlssg_sm86.ini", H(ini)]],
         [S + "\\dl\\plain.dll", S + "\\dl\\version.dll"]),
    ]
    for alt in ("winmm.dll", "DXGI.dll", "d3d12.dll", "dbghelp.dll", "dinput8.dll", "d3d11.dll"):
        cases.append(([["alt/" + alt, H(sm86)], ["alt/dlssg_sm86.ini", H(ini)]], [S + "\\alt\\" + alt]))
        cases.append(([["alt/" + alt, H(sm86)]], [S + "\\alt\\" + alt]))
    for name, data in hostile.items():
        cases.append(([["h/" + name + ".dll", H(data)], ["h/dlssg_sm86.ini", H(ini)]],
                      [S + "\\h\\" + name + ".dll"]))
    for files, picked in cases:
        yield ask(files, [{"op": "identify", "picked": picked}])
        # identify and keep: what the window does with an 'add your own...'
        yield ask(files, [{"op": "identify", "picked": picked}, {"op": "available"}])
    # a dll past _READ_MAX: never read for markers, so an ini decides
    big = base / "big"
    big.mkdir(exist_ok=True)
    (big / "version.dll").write_bytes(_dll(base, "big.dll", blob=b"dlssg_sm86", pad=97 * 1024 * 1024))
    yield {"op": "steps", "prefs": str(base / "nop" / "settings.json"),
           "steps": [{"op": "identify", "picked": [str(big / "version.dll")]}]}
    (big / "dlssg_sm86.ini").write_bytes(ini)
    yield {"op": "steps", "prefs": str(base / "nop" / "settings.json"),
           "steps": [{"op": "identify", "picked": [str(big / "version.dll")]}]}

    # ---- store, stored, available, forget, forgotten
    pick = [["dl/version.dll", H(sm86)], ["dl/dlssg_sm86.ini", H(ini)]]
    store_sm86 = {"op": "store", "key": "sm86",
                  "files": [["version.dll", S + "\\dl\\version.dll"], ["dlssg_sm86.ini", S + "\\dl\\dlssg_sm86.ini"]]}
    after = [{"op": "stored", "key": "sm86"}, {"op": "available"}, {"op": "forgotten", "key": "sm86"},
             {"op": "settings"}]
    prefs_variants = [None, "{}", '{"own_fg_forgotten": ["sm86"]}', '{"own_fg_forgotten": ["enabler", "sm86", "sm86"]}',
                      '{"own_fg_forgotten": "xsm86x"}', '{"own_fg_forgotten": "sm8"}', '{"own_fg_forgotten": {"sm86": 1}}',
                      '{"own_fg_forgotten": 5}', '{"own_fg_forgotten": true}', '{"own_fg_forgotten": null}',
                      '{"own_fg_forgotten": [1, "sm86", null, ["sm86"]]}', '{"own_fg_forgotten": 0}',
                      '{"own_fg_forgotten": ""}', "[1, 2]", "{broken", '"x"', "\ufeff{}",
                      '{"other": "\u00e7", "own_fg_forgotten": ["sm86-winmm"]}']
    for pv in prefs_variants:
        yield ask(pick, [store_sm86] + after, prefs_text=pv)
        yield ask(pick, [{"op": "forgotten", "key": "sm86"}, {"op": "forget", "key": "sm86"},
                         {"op": "forgotten", "key": "sm86"}, {"op": "settings"},
                         store_sm86, {"op": "forgotten", "key": "sm86"}, {"op": "settings"}], prefs_text=pv)
        yield ask(pick, [{"op": "forget", "key": "enabler"}, {"op": "forgotten", "key": "enabler"},
                         {"op": "forgotten", "key": "sm86"}, {"op": "settings"}], prefs_text=pv)
    # replacing an older set, a set picked from inside the store, a missing source
    old = [["app/own-fg/sm86/version.dll", H(plain)], ["app/own-fg/sm86/stale.txt", "TEXT:old"]]
    yield ask(pick + old, [{"op": "stored", "key": "sm86"}, store_sm86] + after)
    yield ask(pick + old + [["app/own-fg/sm86/dlssg_sm86.ini", H(ini)]],
              [{"op": "stored", "key": "sm86"}, {"op": "available"},
               {"op": "store", "key": "sm86", "files": [["version.dll", S + "\\app\\own-fg\\sm86\\version.dll"],
                                                        ["dlssg_sm86.ini", S + "\\app\\own-fg\\sm86\\dlssg_sm86.ini"]]}]
              + after)
    yield ask(pick, [{"op": "store", "key": "sm86", "files": [["version.dll", S + "\\dl\\version.dll"],
                                                              ["dlssg_sm86.ini", S + "\\dl\\gone.ini"]]}] + after)
    yield ask(pick, [{"op": "store", "key": "sm86", "files": [["version.dll", S + "\\dl"]]}] + after)
    yield ask(pick + [["app/own-fg/sm86", "TEXT:a file where the folder goes"]], [store_sm86] + after)
    yield ask(pick + [["app/own-fg/sm86.new/junk.bin", "TEXT:j"], ["app/own-fg/sm86.old/x", "TEXT:o"]],
              [store_sm86] + after)
    yield ask(pick + [["app/own-fg/sm86.new", "TEXT:file"]], [store_sm86] + after)
    yield ask(pick + [["app/own-fg/sm86.old", "TEXT:file"], ["app/own-fg/sm86/version.dll", H(plain)]],
              [store_sm86] + after)
    yield ask(pick + [["app", "TEXT:not a folder"]], [store_sm86, {"op": "forgotten", "key": "sm86"}])
    yield ask(pick, [{"op": "store", "key": "enabler", "files": [["dlss-enabler-headless.dll", S + "\\dl\\version.dll"]]},
                     {"op": "store", "key": "sm86-dxgi", "files": [["dxgi.dll", S + "\\dl\\version.dll"],
                                                                   ["dlssg_sm86.ini", S + "\\dl\\dlssg_sm86.ini"]]},
                     {"op": "available"}, {"op": "stored", "key": "enabler"}, {"op": "stored", "key": "sm86-dxgi"},
                     {"op": "stored", "key": "nope"}, {"op": "forget", "key": "sm86-dxgi"}, {"op": "available"},
                     {"op": "settings"}])
    yield ask(pick, [{"op": "store", "key": "", "files": [["a.dll", S + "\\dl\\version.dll"]]},
                     {"op": "store_dir", "key": ""}, {"op": "available"}])
    yield ask(pick, [{"op": "store", "key": "made-up", "files": [["x\\y.dll", S + "\\dl\\version.dll"]]},
                     {"op": "stored", "key": "made-up"}, {"op": "available"}])
    # read-only and hidden ones in the way
    yield ask(pick + [["app/own-fg/sm86/version.dll", H(plain)]], [store_sm86] + after,
              attrs=[["app/own-fg/sm86/version.dll", True, False]])
    yield ask(pick + [["app/own-fg/sm86/version.dll", H(plain)]], [store_sm86] + after,
              attrs=[["app/own-fg/sm86/version.dll", False, True]])
    yield ask(pick, [store_sm86] + after, attrs=[["dl/version.dll", True, True]])
    for k in list(ownfg.RECIPES) + ["", "nope", "SM86"]:
        yield ask([], [{"op": "store_dir", "key": k}, {"op": "dests", "key": k}, {"op": "label", "key": k},
                       {"op": "stored", "key": k}])

    # ---- recorded
    mans = [None, {}, [], "x", 0, 5, True, [1], {"own_fg": None}, {"own_fg": "x"}, {"own_fg": []},
            {"own_fg": [1]}, {"own_fg": {}}, {"own_fg": {"recipe": "sm86", "files": ["version.dll", "dlssg_sm86.ini"]}},
            {"own_fg": {"recipe": 5, "files": [1, "a", None, "b\\c.dll"]}}, {"own_fg": {"recipe": ["a"], "files": "ab"}},
            {"own_fg": {"recipe": {"k": 1.5}, "files": {"x.dll": 1}}}, {"own_fg": {"recipe": True, "files": 5}},
            {"own_fg": {"recipe": 1.0, "files": True}}, {"own_fg": {"recipe": "", "files": 0}},
            {"own_fg": {"recipe": 1e20, "files": []}}, {"own_fg": {"files": ["\u00e7.dll"]}}]
    for m in mans:
        yield {"op": "steps", "steps": [{"op": "recorded", "man": m}]}

    # ---- refusal
    store_all = []
    for k, r in ownfg.RECIPES.items():
        for _src, dst in r.files:
            store_all.append([f"app/own-fg/{k}/{dst}", H(sm86 if dst.endswith(".dll") else ini)])
    G = S + "\\game"
    refs = [
        ("sm86", [], None, False, None, ""),
        ("nope", [], None, False, None, ""),
        ("", [], None, False, None, ""),
        ("sm86", store_all, None, False, None, ""),
        ("sm86", store_all, None, False, None, "version.dll"),
        ("sm86", store_all, None, False, None, "VERSION.DLL"),
        ("sm86-dxgi", store_all, None, False, None, "dxgi.dll"),
        ("sm86", store_all, None, False, None, "winmm.dll"),
        ("sm86", store_all + [["game/version.dll", H(plain)]], None, False, None, ""),
        ("sm86", store_all + [["game/version.dll", H(sm86)]], None, False, None, ""),
        ("sm86", store_all + [["game/version.dll", H(sm86)], ["game/dlssg_sm86.ini", "TEXT:other"]], None, False, None, ""),
        ("sm86", store_all + [["game/version.dll", H(plain)]], None, False, ["version.dll"], ""),
        ("sm86", store_all + [["game/version.dll", H(plain)]], None, False, ["other.dll"], ""),
        ("sm86", store_all + [["game/version.dll", H(plain)]], {"files": ["Version.dll"]}, False, None, ""),
        ("sm86", store_all + [["game/version.dll", H(plain)]], {"files": ["Version.dll"]}, True, None, ""),
        ("sm86", store_all + [["game/version.dll", H(plain)]], {"files": ["sub\\..\\version.dll", "VERSION.DLL"]}, True, None, ""),
        ("sm86", store_all + [["game/version.dll", H(plain)]],
         {"own_fg": {"recipe": "enabler", "files": ["VERSION.dll"]}}, False, None, ""),
        ("sm86", store_all + [["game/version.dll/", ""]], None, False, None, ""),
        ("enabler", store_all + [["game/dlss-enabler-headless.dll", H(plain)]], {"files": 5}, False, None, ""),
        ("enabler", store_all + [["game/dlss-enabler-headless.dll", H(plain)]], {"files": "dlss"}, True, None, ""),
        ("enabler", store_all, {"files": 5}, False, None, ""),
        ("sm86", [["game/version.dll", H(plain)], ["game/dlssg_sm86.ini", H(ini)]],
         {"own_fg": {"recipe": "sm86", "files": ["version.dll", "dlssg_sm86.ini"]}}, False, None, ""),
        ("sm86", [["game/version.dll", H(plain)], ["game/dlssg_sm86.ini", H(ini)]],
         {"own_fg": {"recipe": "sm86", "files": ["version.dll", "dlssg_sm86.ini"]}}, True, None, ""),
        ("sm86", [["game/version.dll", H(plain)]],
         {"own_fg": {"recipe": "sm86", "files": ["version.dll"]}}, False, None, ""),
        ("sm86", [["game/version.dll", H(plain)], ["game/dlssg_sm86.ini", H(ini)]],
         {"own_fg": {"recipe": "sm86", "files": ["version.dll"]}}, False, None, ""),
        ("sm86", [["game/version.dll", H(plain)], ["game/dlssg_sm86.ini", H(ini)]],
         {"own_fg": {"recipe": "sm86", "files": ["version.dll"]}}, False, None, "dlssg_sm86.ini"),
        ("sm86", store_all, [1], False, None, ""),
        ("sm86", [], "man", False, None, ""),
        ("sm86", store_all + [["game/version.dll", H(sm86)]], None, False, None, ""),
    ]
    for key, files, man, rc, optis, proxy in refs:
        st = {"op": "refusal", "root": G, "key": key, "opti_proxy": proxy, "man": man,
              "route_changes": rc, "optis": optis}
        yield ask(files + [["game/", ""]], [st])
    yield ask(store_all + [["game/version.dll", H(sm86)]],
              [{"op": "refusal", "root": G, "key": "sm86", "man": None}],
              attrs=[["app/own-fg/sm86/version.dll", False, True]])
    yield ask([["game/version.dll", H(plain)]], [{"op": "refusal", "root": G + "\\" + U, "key": "sm86-winmm",
                                                  "man": None}])

    # ---- remove_leftovers
    B = ".dlss5-autopilot-backup"
    rec = {"own_fg": {"recipe": "sm86", "files": ["version.dll", "dlssg_sm86.ini"]}}
    lefts = [
        ([["game/version.dll", H(sm86)], ["game/dlssg_sm86.ini", H(ini)]], rec, "", []),
        ([["game/version.dll", H(sm86)], ["game/dlssg_sm86.ini", H(ini)]], rec, "sm86", []),
        ([["game/version.dll", H(sm86)], ["game/dlssg_sm86.ini", H(ini)]], rec, "sm86-dxgi", []),
        ([["game/version.dll", H(sm86)], ["game/version.dll" + B, H(plain)]], rec, "enabler", []),
        ([["game/version.dll" + B, H(plain)]], rec, "", []),
        ([], rec, "", []),
        ([["game/version.dll", H(sm86)]], rec, "", [["game/version.dll", True, False]]),
        ([["game/version.dll", H(sm86)], ["game/version.dll" + B, H(plain)]], rec, "",
         [["game/version.dll" + B, False, True]]),
        ([["game/version.dll/", ""], ["game/dlssg_sm86.ini", H(ini)]], rec, "", []),
        ([["game/sub/x.dll", H(sm86)], ["game/sub/x.dll" + B, H(plain)], ["game/" + U + ".dll", "TEXT:u"]],
         {"own_fg": {"recipe": "x", "files": ["sub\\x.dll", "sub/x.dll", U + ".dll", 5, "missing.dll"]}}, "", []),
        ([["game/version.dll", H(sm86)]], {"own_fg": {"files": "ab"}}, "", []),
        ([["game/version.dll", H(sm86)]], {"own_fg": {"files": 7}}, "", []),
        ([["game/version.dll", H(sm86)]], [1], "", []),
        ([["game/version.dll", H(sm86)]], None, "", []),
    ]
    for files, man, keep, attrs in lefts:
        yield ask(files + [["game/", ""]], [{"op": "remove_leftovers", "root": G, "man": man, "keep_key": keep}],
                  attrs=attrs)

    # ---- the game folders on this machine, read only, against a full store
    shared = base / "store"
    for rel, hx in store_all:
        p = shared / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(bytes.fromhex(hx))
    sp = str(shared / "app" / "settings.json")
    for g in games:
        steps = []
        for k in ownfg.RECIPES:
            for proxy in ("", "dxgi.dll", "winmm.dll"):
                steps.append({"op": "refusal", "root": str(g), "key": k, "opti_proxy": proxy, "man": None})
            steps.append({"op": "refusal", "root": str(g), "key": k, "man": {"files": ["version.dll", "dxgi.dll"]},
                          "route_changes": True, "optis": ["dxgi.dll"]})
        yield {"op": "steps", "prefs": sp, "steps": steps}
        yield {"op": "steps", "prefs": str(base / "empty" / "settings.json"),
               "steps": [{"op": "refusal", "root": str(g), "key": "sm86",
                          "man": {"own_fg": {"recipe": "sm86", "files": ["version.dll", "dlssg_sm86.ini"]}}},
                         {"op": "available"}]}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
class _ListOnly:
    """ownfg-forgotten: core/'s prefs, with own_fg_forgotten read as a list
    only (a hand-edited string/dict/number is no list of keys)."""
    def __getattr__(self, name):
        return getattr(prefs, name)

    def get(self, key, default=None):
        v = prefs.get(key, default)
        if key == ownfg.FORGOTTEN and not isinstance(v, list):
            return []
        return v


def py_fixed(req):
    if req.get("op") != "steps" or not any(s.get("op") in ("forget", "forgotten", "store")
                                           for s in req.get("steps", ()) if isinstance(s, dict)):
        return None
    old = ownfg.prefs
    ownfg.prefs = _ListOnly()
    try:
        return {"id": "ownfg-forgotten", "ans": py_answer(req)}
    finally:
        ownfg.prefs = old


def FIXED(base):
    def st(keys):
        body = ",\r\n".join(f'    "{k}"' for k in keys)
        return '{\r\n  "own_fg_forgotten": [\r\n' + body + '\r\n  ]\r\n}'

    def ans(first, keys):
        t = st(keys)
        return {"a": [{"ok": first}, {"ok": None}, {"ok": t}],
                "files": [["app/", ""], ["app/settings.json", t.encode().hex()]]}
    req = {"op": "steps", "dir": str(base / "fixo"), "attrs": [],
           "files": [["app/settings.json", 'TEXT:{"own_fg_forgotten": "xsm86x"}']],
           "steps": [{"op": "forgotten", "key": "sm86"}, {"op": "forget", "key": "sm86"}, {"op": "settings"}]}
    return [{"id": "ownfg-forgotten", "req": req,
             "py": ans(True, list("xsm86x") + ["sm86"]), "rs": ans(False, ["sm86"])}]
