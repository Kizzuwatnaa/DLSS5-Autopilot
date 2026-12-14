r"""core/emulators.py against the port: the profiles, where emulators are
searched for (env folders, drive roots, Steam libraries, Add/Remove
Programs), and the backend edit - read, set, set again, restore - on config
files in every place each emulator keeps one.

The config files carry what people's files carry: CRLF and LF, a BOM, no
final newline, comments after the value, quoted values, bytes that are not
UTF-8, the key in another section, the key spelled in another case
(including the letters re.IGNORECASE folds further: U+0130 for i, U+017F
for s, U+212A for k), and a file Windows will not let us write. The search
worlds are games.py's; writes happen in each side's own folder.
"""
from __future__ import annotations

from pathlib import Path

from core import emulators

from . import make_pe
from .games import REG_BASE, build_world, reg_wipe, run, side_answer

ST = lambda r: [r[0], str(r[1]) if r[1] is not None else None]  # noqa: E731


def _try(f):
    try:
        return f()
    except Exception as e:
        return {"err": type(e).__name__}


def _call(req: dict, progress):
    op = req["op"]
    exe = Path(req.get("exe", ""))
    prof = lambda: next(p for p in emulators.PROFILES if p.key == req["key"])  # noqa: E731
    if op == "profiles":
        return [[p.key, p.name, p.system, list(p.exes), p.d3d, p.renderer_hint, p.note] for p in emulators.PROFILES]
    if op == "profile_for":
        p = emulators.profile_for(exe)
        return p.key if p else None
    if op == "search_roots":
        return [str(r) for r in emulators._search_roots()]
    if op == "registry_locations":
        return [str(r) for r in emulators._registry_locations()]
    if op == "scan":
        return [[p.key, str(x)] for p, x in emulators.scan(progress)]
    if op == "locate":
        spec = emulators._BACKENDS.get(req["key"])
        if spec:
            return [str(x) for x in spec.locate(exe)]
        ro = emulators._READ_ONLY.get(req["key"])
        return [str(x) for x in ro[1](exe)] if ro else []
    if op == "backend_status":
        return ST(emulators.backend_status(prof(), exe))
    if op == "set_backend":
        return emulators.set_backend(prof(), exe)
    if op == "restore_backend":
        return emulators.restore_backend(prof(), exe)
    if op == "cycle":
        p = prof()
        return [_try(lambda: emulators.set_backend(p, exe)), _try(lambda: ST(emulators.backend_status(p, exe))),
                _try(lambda: emulators.set_backend(p, exe)), _try(lambda: emulators.restore_backend(p, exe)),
                _try(lambda: ST(emulators.backend_status(p, exe))), _try(lambda: emulators.restore_backend(p, exe))]
    if op == "lines":
        spec = emulators._BACKENDS[req["key"]]
        text = bytes.fromhex(req["hex"]).decode("utf-8", errors="surrogateescape")
        lines = text.splitlines(keepends=True)
        raw = emulators._raw_value(lines, spec)
        out = "".join(emulators._set_value(lines, spec, req["value"]))
        return {"n": len(lines), "find": emulators._find_line(lines, spec), "raw": raw,
                "human": emulators._human(spec, raw), "human_of": emulators._human(spec, req["value"]),
                "set": out.encode("utf-8", errors="surrogateescape").hex()}
    if op == "is_header":
        return emulators._is_header(req["line"], req["section"])
    if op == "constants":
        return {"suffix": emulators.BACKUP_SUFFIX}
    raise KeyError(op)


def py_answer(req: dict):
    if req.get("dir"):
        return side_answer(req, lambda r: run(r, lambda progress: _call(r, progress)))
    return run(req, lambda progress: _call(req, progress))


# ------------------------------------------------------------- fixtures

def _cfgs() -> dict:
    """Config texts per backend: name -> bytes."""
    I = "\u0130"
    return {
        "duckstation": {
            "dxgi": b"[GPU]\r\nRenderer = D3D11\r\n",
            "vk": b"[Main]\r\nX=1\r\n[GPU]\r\nRenderer = Vulkan ; mine\r\nScale = 2\r\n",
            "nokey": b"[GPU]\nScale = 2\n[Other]\nRenderer = Vulkan\n",
            "nosec": b"[Main]\nX=1",
            "bom": b"\xef\xbb\xbf[GPU]\nrenderer=automatic\n",
            "odd": b"[ gpu ]\n  RENDERER\t=\t\"OpenGL\"\t# c\n\xff\xfe\n",
            "empty": b"",
            "inline": b"[GPU] \nRenderer=\n",
            "weird": "[GPU]\x0bRenderer = Software\x0cnext\x1c[x]\x85Renderer = D3D12\u2028".encode("utf-8"),
        },
        "pcsx2": {
            "dxgi": b"[EmuCore/GS]\nRenderer = 15\n",
            "vk": b"[EmuCore/GS]\nRenderer = 14\n",
            "auto": b"[EmuCore]\nX=1\n[EmuCore/GS]\r\nRenderer = -1\r\n",
            "nokey": b"[UI]\nA=1\n",
            "num": b"[EmuCore/GS]\nRenderer = 99\n",
        },
        "dolphin": {
            "dxgi": b"[Core]\nGFXBackend = D3D\n",
            "vk": b"[General]\n[Core]\nGFXBackend = Vulkan\nCPUCore = 1\n",
            "sw": b"[Core]\nGFXBackend = Software Renderer\n",
            "lower": b"[core]\ngfxbackend = ogl\n",
            "dotted": "[Core]\nGFXBACKEND = OGL\n".encode(),
        },
        "ppsspp": {
            "dxgi": b"[Graphics]\nGraphicsBackend = 2 (DIRECT3D11)\n",
            "vk": b"[Graphics]\nGraphicsBackend = 3 (VULKAN)\n",
            "gl": b"[Graphics]\nGraphicsBackend = 0\n",
            "dotted_i": f"[Graphics]\nGraph{I}csBackend = 3\n".encode(),
            "dotless_i": "[Graphics]\nGraph\u0131csBackend = 3\n".encode(),
            "named": b"[Graphics]\nGraphicsBackend = DIRECT3D11\n",
            "spaces": b"[Graphics]\nGraphicsBackend =    \n",
        },
        "xenia": {
            "dxgi": b'[GPU]\ngpu = "d3d12"\n',
            "vk": b'[GPU]\ngpu = "vulkan"   # GPU backend\n[Display]\n',
            "any": b'[APU]\n[GPU]\r\ngpu = "any"\r\n',
            "unquoted": b"[GPU]\ngpu = vulkan\n",
            "nogpu": b'[CPU]\ncpu = "x64"',
        },
        "retroarch": {
            "dxgi": b'video_driver = "d3d12"\n',
            "gl": b'menu_driver = "ozone"\r\nvideo_driver = "gl"\r\naudio = "x"\r\n',
            "nokey": b'menu_driver = "ozone"',
            "long_s": 'video_driver = "vulkan"\nvideo_\u017fhader = "x"\nvideo_driver = "gl"\n'.encode(),
            "kelvin": 'video_driver = "glcore"\n'.encode(),
            "comment": b'# video_driver = "gl"\nvideo_driver = "sdl2" ; x\n',
            "section": b'[x]\nvideo_driver = "gl"\n',
            "bin": b'video_driver = "gdi"\n\x80\x81\xc3(\n',
        },
        "rpcs3": {
            "vk": b"Core:\n  PPU: x\nVideo:\n  Renderer: Vulkan\n",
            "gl": b"Video:\r\n  renderer:   OpenGL   \r\n",
            "odd": b"Video:\n  Renderer: Metal\n",
            "none": b"Video:\n  Resolution: 1280x720\n",
        },
        "cemu": {
            "vk": b"<content><Graphic><api>1</api></Graphic></content>",
            "gl": b"<content><Graphic><API> 0 </API></Graphic></content>",
            "metal": "<Graphic><ap\u0130>2</ap\u0130></Graphic>".encode(),
            "odd": "<Graphic><api>\u0661</api></Graphic>".encode(),
            "none": b"<content></content>",
        },
    }


# where each emulator looks: (rel config path, marker files beside the exe)
_PLACES = {
    "duckstation": [("emu/settings.ini", []), ("emu/settings.ini", ["emu/portable.txt"]),
                    ("home/Documents/DuckStation/settings.ini", []), ("la/DuckStation/settings.ini", [])],
    "pcsx2": [("emu/inis/PCSX2.ini", ["emu/portable.ini"]), ("emu/inis/PCSX2.ini", ["emu/portable.txt"]),
              ("emu/inis/PCSX2.ini", []), ("home/Documents/PCSX2/inis/PCSX2.ini", [])],
    "dolphin": [("emu/User/Config/Dolphin.ini", ["emu/portable.txt"]),
                ("home/Documents/Dolphin Emulator/Config/Dolphin.ini", []),
                ("ad/Dolphin Emulator/Config/Dolphin.ini", [])],
    "ppsspp": [("emu/memstick/PSP/SYSTEM/ppsspp.ini", []),
               ("home/Documents/PPSSPP/PSP/SYSTEM/ppsspp.ini", ["emu/installed.txt"]),
               ("stick/PSP/SYSTEM/ppsspp.ini", ["emu/installed.txt=STICK"]),
               ("emu/memstick/PSP/SYSTEM/ppsspp.ini", ["emu/installed.txt=\ufeff  "])],
    "xenia": [("emu/xenia.config.toml", ["emu/portable.txt"]), ("emu/xenia-canary.config.toml", ["emu/portable.txt"]),
              ("home/Documents/Xenia/xenia.config.toml", []), ("home/Documents/Xenia/xenia-canary.config.toml", [])],
    "retroarch": [("emu/retroarch.cfg", []), ("ad/RetroArch/retroarch.cfg", [])],
    "rpcs3": [("emu/config.yml", [])],
    "cemu": [("emu/settings.xml", []), ("ad/Cemu/settings.xml", [])],
}
_EXES = {"duckstation": "duckstation-qt-x64.exe", "pcsx2": "pcsx2-qt.exe", "dolphin": "Dolphin.exe",
         "ppsspp": "PPSSPPWindows64.exe", "xenia": "xenia.exe", "retroarch": "retroarch.exe",
         "rpcs3": "rpcs3.exe", "cemu": "Cemu.exe"}


def _side_env():
    return {"USERPROFILE": "{side}\\home", "LOCALAPPDATA": "{side}\\la", "APPDATA": "{side}\\ad",
            "HOMEDRIVE": None, "HOMEPATH": None}


def requests(base: Path, game_folders: list[Path]):
    yield {"op": "profiles"}
    yield {"op": "constants"}
    for p in emulators.PROFILES:
        for e in p.exes:
            for x in (e, e.upper(), e.lower(), "C:\\x\\" + e, e + ".bak"):
                yield {"op": "profile_for", "exe": x}
    for x in ("", "C:\\", "notanemu.exe", "eden.EXE", "C:\\Games\\Play.exe", "play.exe"):
        yield {"op": "profile_for", "exe": x}

    # the search, in games.py's worlds
    reg_wipe()
    worlds = {w: build_world(base, w, h) for w, h in (("a", ""), ("emu_type", "emu_type"))}
    worlds["c"] = {"env": {"PROGRAMDATA": "", "LOCALAPPDATA": None, "APPDATA": "",
                           "USERPROFILE": str(base / "nohome"), "ProgramFiles": None,
                           "ProgramFiles(x86)": str(base / "nope")},
                   "reg": f"{REG_BASE}\\empty", "drives": str(base / "nodrives"), "cwd": str(base)}
    for wd in worlds.values():
        for op in ("search_roots", "registry_locations", "scan"):
            yield {"op": op, **wd}
    reg_wipe()

    # the backends, one side folder per question
    side = str(base / "side")
    cfgs = _cfgs()
    for key, places in _PLACES.items():
        exe = f"{{side}}\\emu\\{_EXES[key]}"
        for variant in (_EXES[key], "xenia_canary.exe") if key == "xenia" else (_EXES[key],):
            exe = f"{{side}}\\emu\\{variant}"
            for rel, markers in places:
                for cname, body in cfgs[key].items():
                    files = [["emu/" + variant, ""]]
                    for m in markers:
                        if "=" in m:
                            m, val = m.split("=", 1)
                            if val == "STICK":
                                val = "{side}\\stick"
                            files.append([m, "TEXT:" + val])
                        else:
                            files.append([m, ""])
                    files.append([rel, body.hex()])
                    common = {"key": key, "exe": exe, "dir": side, "env": _side_env(), "files": files}
                    yield {"op": "locate", **common}
                    yield {"op": "backend_status", **common}
                    yield {"op": "cycle", **common}
                    yield {"op": "restore_backend", **common,
                           "files": files + [[rel + emulators.BACKUP_SUFFIX, b"old".hex()]]}
                    yield {"op": "set_backend", **common,
                           "files": files + [[rel + emulators.BACKUP_SUFFIX, b"kept".hex()]]}
                # the config Windows will not let us write, a folder where
                # the file should be, nothing at all
                body = list(cfgs[key].values())[1]
                files = [["emu/" + variant, ""]] + [[m.split("=")[0], ""] for m in markers] + [[rel, body.hex()]]
                common = {"key": key, "exe": exe, "dir": side, "env": _side_env()}
                yield {"op": "cycle", **common, "files": files, "attrs": [[rel, True, False]]}
                yield {"op": "cycle", **common, "files": files, "attrs": [[rel, False, True]]}
                yield {"op": "restore_backend", **common,
                       "files": files + [[rel + emulators.BACKUP_SUFFIX, b"old".hex()]], "attrs": [[rel, True, False]]}
                yield {"op": "cycle", **common, "files": [["emu/" + variant, ""], [rel + "/", ""]]}
                yield {"op": "cycle", **common, "files": [["emu/" + variant, ""]]}
    for p in emulators.PROFILES:
        if p.key not in _PLACES:
            yield {"op": "cycle", "key": p.key, "exe": "{side}\\emu\\x.exe", "dir": side, "env": _side_env(),
                   "files": []}
            yield {"op": "backend_status", "key": p.key, "exe": "C:\\nope\\x.exe"}
            yield {"op": "locate", "key": p.key, "exe": "C:\\nope\\x.exe"}

    # the line editor on its own, every text x every value
    texts = [b"", b"\n", b"\r\n", b"[", b"]", b"[]", b"[GPU", b"x", b"\xef\xbb\xbf\xef\xbb\xbf[GPU]\nRenderer=D3D11",
             b"\r", b"a\rb\rc", b"Renderer = x # y ; z\n", b'Renderer = "a;b" # c', b'Renderer = "unterminated\n',
             b"Renderer==x\n", b"  Renderer  =  \t  \n", b"\x80Renderer = x\n", "Renderer = \u2028x\n".encode(),
             "\u0085Renderer = x".encode(), b"Renderer = x\n\n", b"Renderer = x\r\r\n", b"Renderer = x\n\r"]
    values = ["D3D12", "15", "", "x y", "d3d11", "\u00fc", "2 (DIRECT3D11)", "3 (VULKAN)", "D3D"]
    for key, cs in cfgs.items():
        if key not in emulators._BACKENDS:
            continue
        spec = emulators._BACKENDS[key]
        pre = (f"[{spec.section}]\n" if spec.section else "").encode()
        extra = [t for t in cs.values()] + [pre + t for t in texts] + texts
        extra += [pre + t.replace(b"Renderer", spec.key.encode()) for t in texts]
        for t in extra:
            for v in values:
                yield {"op": "lines", "key": key, "hex": t.hex(), "value": v}
    for line, sec in (("[GPU]", "gpu"), (" [ GPU ] \n", "GPU"), ("\ufeff[GPU]", "GPU"), ("[GPU", "GPU"),
                      ("[]", ""), ("[ ]", ""), ("[", ""), ("[EmuCore/GS]\r\n", "emucore/gs"), ("[G\u0130]", "gi"),
                      ("x[GPU]", "GPU"), ("[GPU]x", "GPU"), ("[\u00c9]", "\u00e9")):
        yield {"op": "is_header", "line": line, "section": sec}

    # this machine, read-only
    for op in ("search_roots", "registry_locations", "scan"):
        yield {"op": op}
    for d in game_folders:
        for x in list(d.glob("*.exe"))[:20]:
            yield {"op": "profile_for", "exe": str(x)}
    for p in emulators.PROFILES:
        for e in p.exes[:1]:
            yield {"op": "locate", "key": p.key, "exe": f"C:\\Emu\\{e}"}
            yield {"op": "backend_status", "key": p.key, "exe": f"C:\\Emu\\{e}"}
    make_pe  # noqa: B018  (the worlds above build their exes with it)


# --- fix round (PORTING.md "Fixed in the port"): the twin lives in games.py
def py_fixed(req):
    from .games import fix_id, twin
    with twin():
        ans = py_answer(req)
    return {"id": fix_id(req), "ans": ans}
