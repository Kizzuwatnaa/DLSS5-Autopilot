r"""core/openxr.py against the port, on the same fake winreg, folders and
scratch key as the vulkan diff (see rustdiff/vulkan.py): foreign and
disabled registrations on both lists, stale paths, odd names and value
types, ours already registered, every manifest shape in ReShade's setup,
files in the way, a hive that refuses; the real HKCU under
Software\dlss5-rustdiff-test; this machine's own list, read-only.
"""
from __future__ import annotations

import json
from pathlib import Path

from core import openxr

from . import vulkan as vd

KEY = openxr.LAYER_KEY


def _call(req, log):
    op = req["op"]
    if op == "layer_dir":
        return str(openxr.layer_dir())
    if op == "registrations":
        return [[str(p), v] for p, v in openxr.registrations()]
    if op == "cheeky_layers":
        return [[str(p), v] for p, v in openxr.cheeky_layers()]
    if op == "existing_registration":
        p = openxr.existing_registration()
        return None if p is None else str(p)
    if op == "is_ours":
        return openxr.is_ours(Path(req["path"]))
    if op == "install_layer":
        m, new = openxr.install_layer(Path(req.get("setup", "")), log)
        return [str(m), new]
    if op == "unregister":
        return openxr.unregister()
    raise LookupError(op)


def py_answer(req):
    if req.get("live"):
        assert req["op"] not in ("install_layer", "unregister")
    return vd.run(req, lambda log: _call(req, log), openxr)


XR_SHAPES = dict(vd.SHAPES, **{
    "api5": b'{"api_layer": 5}', "apilist": b'{"api_layer": [1, 2]}', "apistr": b'{"api_layer": "x"}',
    "apinull": b'{"api_layer": null}', "apitrue": b'{"api_layer": true}', "apiempty": b'{"api_layer": {}}',
    "apiuni": json.dumps({"api_layer": {"name": "\u00e7\U0001f600", "library_path": 5}}).encode()})


def _setup(shape="good", drop=()):
    m = {openxr.DLL: b"MZ64", openxr.MANIFEST: vd._xr() if XR_SHAPES[shape] is None else XR_SHAPES[shape],
         "ReShade64.json": vd.GOOD64}
    for k in drop:
        m.pop(k, None)
    return vd._zip(m)


def _ours(q, files=True, value=0, store="u"):
    p = q.layer / openxr.MANIFEST
    if files:
        q.file(q.layer / openxr.DLL, b"MZ64")
        q.file(p, vd._xr())
    q.reg(store, p, value, key=KEY)


def _foreign(q, store, rel, value=0, exists=True, data=None):
    p = q.d / "foreign" / rel
    if exists:
        q.file(p, data or vd._xr())
    q.reg(store, p, value, key=KEY)
    return p


def _worlds():
    out = [
        lambda q: None,
        lambda q: _ours(q),
        lambda q: _ours(q, value=1),
        lambda q: _ours(q, files=False),
        lambda q: _ours(q, store="m64"),
        lambda q: _foreign(q, "u", "RS/ReShade64_XR.json"),
        lambda q: _foreign(q, "u", "RS/ReShade64_XR.json", value=1),
        lambda q: _foreign(q, "u", "RS/ReShade64_XR.json", exists=False),
        lambda q: _foreign(q, "m64", "PD/ReShade/ReShade64_XR.json"),
        lambda q: _foreign(q, "m32", "PD/ReShade/ReShade32_XR.json"),
        lambda q: (_foreign(q, "u", "a/ReShade64_XR.json", value=1), _ours(q)),
        lambda q: (_foreign(q, "u", "a/ReShade64_XR.json", exists=False), _ours(q)),
        lambda q: (_ours(q), _foreign(q, "m64", "b/ReShade64_XR.json")),
        lambda q: (_foreign(q, "u", "a/ReShade64_XR.json"), _foreign(q, "m64", "a/ReShade64_XR.json")),
        lambda q: _foreign(q, "u", "Nsight/XR_LAYER_NV_nomad.json"),
        # CheekyFoveatedDLSS's machine-wide layer, beside ours and alone
        lambda q: _foreign(q, "m64", "PF/CheekyFoveatedDLSS/OpenXR/XR_APILAYER_CHEEKY_foveated_dlss.json"),
        lambda q: (_ours(q), _foreign(q, "m64", "PF/CheekyFoveatedDLSS/OpenXR/XR_APILAYER_CHEEKY_foveated_dlss.json",
                                      value=1)),
        lambda q: _foreign(q, "u", "c/cheeky.JSON", exists=False),
        lambda q: _foreign(q, "m32", "PF86/Cheeky/x_cheeky_reshade.json"),
    ]

    def odd(q):
        d = q.d / "foreign"
        for i, v in enumerate(["0", "", {"bytes": [0]}, {"bytes": []}, None, ["0"], 2 ** 40, 0]):
            _foreign(q, "u", f"o{i}/ReShade_XR.json", value=v)
        q.file(d / "r" / "ReShade64_XR.json", vd._xr())
        for name in ["reshade.json", "", "C:", "RESHADE.JSON", "x/reshade/y.json",
                     str(d / "reshade" / "layer.json"), str(d / "r" / "ReShade64_XR.json").replace("\\", "/"),
                     str(d / "r" / "ReShade64_XR.json").upper(), str(d / "r") + "\\\\ReShade64_XR.json",
                     str(d / "r" / "ReShade64_XR.json") + ".off", "relative\\ReShade.json",
                     "C:reshade.json", "\\\\srv\\share\\ReShade.json", str(d / "\u00e7" / "ReShade\u00c7.json")]:
            q.reg("u", name, 0, key=KEY)
        q.folder(d / "dir.reshade.json")
        q.reg("u", d / "dir.reshade.json", 0, key=KEY)
    out.append(odd)
    return out


def requests(base: Path, games):
    yield from _live()
    base = Path(base)
    for world in _worlds():
        for op in ("registrations", "existing_registration", "unregister", "layer_dir", "cheeky_layers"):
            for deny in ((), ("u",)):
                q = vd.Q(base)
                world(q)
                yield q.req(op, deny=deny)
        for deny in ((), ("u",)):
            q = vd.Q(base)
            world(q)
            q.file(q.d / "setup.exe", _setup())
            yield q.req("install_layer", setup=str(q.d / "setup.exe"), deny=deny)
    for shape in XR_SHAPES:
        q = vd.Q(base)
        q.file(q.d / "setup.exe", _setup(shape))
        yield q.req("install_layer", setup=str(q.d / "setup.exe"))
        q = vd.Q(base)
        _ours(q)
        q.file(q.d / "setup.exe", _setup(shape))
        yield q.req("install_layer", setup=str(q.d / "setup.exe"))
    setups = [b"MZ not a zip", b"", _setup(drop=[openxr.DLL]), _setup(drop=[openxr.MANIFEST]),
              vd._zip({"x/RESHADE64.DLL": b"a", "y/reshade64_xr.JSON": vd._xr()})]
    for data in setups:
        q = vd.Q(base)
        q.file(q.d / "setup.exe", data)
        yield q.req("install_layer", setup=str(q.d / "setup.exe"))
    q = vd.Q(base)
    yield q.req("install_layer", setup=str(q.d / "missing.exe"))
    blockers = [
        lambda q: q.file(q.local / "dlss5-autopilot", b"x"),
        lambda q: q.file(q.layer / openxr.DLL, b"old", 0x1),
        lambda q: q.file(q.layer / openxr.MANIFEST, b"old", 0x1),
        lambda q: q.file(q.layer / openxr.MANIFEST, b"old", 0x2),
        lambda q: q.folder(q.layer / openxr.DLL),
    ]
    for block in blockers:
        for ours in (False, True):
            q = vd.Q(base)
            block(q)
            if ours:
                q.reg("u", q.layer / openxr.MANIFEST, 0, key=KEY)
            q.file(q.d / "setup.exe", _setup())
            yield q.req("install_layer", setup=str(q.d / "setup.exe"))
    q = vd.Q(base)
    q.file(q.d / "setup.exe", _setup())
    yield q.req("install_layer", setup=str(q.d / "setup.exe"), fail=[str(q.layer / openxr.MANIFEST)])
    q = vd.Q(base)
    _ours(q)
    for p in [q.layer / openxr.MANIFEST, str(q.layer / openxr.MANIFEST).upper(),
              str(q.layer / openxr.MANIFEST).replace("\\", "/"), q.layer / "x" / "y.json", q.layer,
              q.layer / ".." / "reshade-vulkan" / "z.json", "z.json", "", "C:\\", "a\0b",
              "\\\\?\\" + str(q.layer / openxr.MANIFEST)]:
        yield q.req("is_ours", path=str(p))
    for env in ({"LOCALAPPDATA": None}, {"LOCALAPPDATA": ""}, {"LOCALAPPDATA": "C:/x//y/"}):
        for op in ("layer_dir", "is_ours"):
            q = vd.Q(base)
            r = q.req(op, path="ReShade64_XR.json")
            r["env"] = env
            yield r
    # the real HKCU, scratch key only
    key = vd.SCRATCH + r"\Implicit"
    for seeded in ("none", "ours", "foreign", "foreign-off"):
        for op in ("install_layer", "unregister", "registrations", "existing_registration"):
            q = vd.Q(base)
            seed = []
            if seeded == "ours":
                _ours(q)
                seed = [[e[2], e[3]] for e in q.entries]
            elif seeded.startswith("foreign"):
                p = _foreign(q, "u", "RS/ReShade64_XR.json")
                seed = [[str(p), 1 if seeded.endswith("off") else 0], ["C:\\nope\\ReShade_XR.json", 0],
                        [str(p) + ".txt", "0"]]
            q.entries = []
            q.file(q.d / "setup.exe", _setup())
            r = q.req(op, setup=str(q.d / "setup.exe"))
            del r["reg"]
            r["real"] = key
            r["seed"] = seed
            yield r


def _live():
    for op in ("registrations", "existing_registration", "layer_dir", "cheeky_layers"):
        yield {"op": op, "live": True}
    import winreg
    names = []
    for hive in (winreg.HKEY_CURRENT_USER, winreg.HKEY_LOCAL_MACHINE):
        try:
            with winreg.OpenKey(hive, KEY) as k:
                i = 0
                while True:
                    try:
                        names.append(winreg.EnumValue(k, i)[0])
                    except OSError:
                        break
                    i += 1
        except OSError:
            pass
    for n in names + [str(openxr.layer_dir() / openxr.MANIFEST)]:
        yield {"op": "is_ours", "live": True, "path": n}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
def _install_layer_fixed(setup_exe, log=None):
    """vulkan-manifest: core/'s install_layer with every failure to rewrite
    the setup's manifest (not UTF-8, too deep, api_layer not an object)
    leaving it as it came."""
    log = log or (lambda *_: None)
    found = openxr.existing_registration()
    if found is not None and not openxr.is_ours(found):
        log(f"      ReShade's OpenXR layer is already registered ({found}); reusing it")
        return found, False
    from core import net
    d = openxr.layer_dir()
    d.mkdir(parents=True, exist_ok=True)
    try:
        net.extract_one(setup_exe, openxr.DLL, d / openxr.DLL)
        net.extract_one(setup_exe, openxr.MANIFEST, d / openxr.MANIFEST)
    except OSError as e:
        raise RuntimeError(f"{openxr.DLL} is in use by a running Vulkan or OpenXR "
                           f"program - close it and install again ({e})") from e
    manifest = d / openxr.MANIFEST
    try:
        data = json.loads(manifest.read_text(encoding="utf8"))
        data.setdefault("api_layer", {})["library_path"] = f".\\{openxr.DLL}"
        manifest.write_text(json.dumps(data, indent=2), encoding="utf8")
    except Exception:
        pass
    if found is not None:
        log(f"      ReShade's OpenXR layer is registered for this user ({manifest})")
        return manifest, False
    try:
        openxr._register(manifest)
    except OSError as e:
        raise RuntimeError(f"Could not register the OpenXR layer: {e}") from e
    log(f"      registered {openxr.LAYER_NAME} for this user")
    log(f"      {manifest}")
    return manifest, True


def py_fixed(req):
    if req.get("op") != "install_layer" or req.get("live"):
        return None
    old = openxr.install_layer
    openxr.install_layer = _install_layer_fixed
    try:
        return {"id": "vulkan-manifest", "ans": py_answer(req)}
    finally:
        openxr.install_layer = old

