r"""core/vulkan.py against the port.

Every question but the live ones runs on a fake winreg (a list in memory,
installed as sys.modules["winreg"] for the call) that both sides seed from
the question's "reg": HKCU as one list, HKLM as a 64-bit and a 32-bit one,
a hive whose keys refuse writing (no administrator), value names whose
SetValueEx raises. Foreign layers, disabled ones, stale paths, duplicate
names in both lists, garbage value types and odd names are all in there.
The question's folder holds %LOCALAPPDATA% (our layer dir), Program Files
(the machine copy, through the fake ProgramFilesDir), foreign manifests
and ReShade's "setup" zip in every manifest shape; the answer is the
result, the log lines, the registry after and every byte left on disk.

A smaller set runs on the real HKCU under Software\dlss5-rustdiff-test
(reset before, deleted after; never elevated, so HKLM is never written),
and the live set reads this machine's own lists, read-only.
"""
from __future__ import annotations

import ctypes
import io
import itertools
import json
import os
import shutil
import sys
import zipfile
from pathlib import Path

from core import vulkan, wincrash

SCRATCH = r"Software\dlss5-rustdiff-test"
CURRENT = r"SOFTWARE\Microsoft\Windows\CurrentVersion"
KEY = vulkan.LAYER_KEY

# ----------------------------------------------------------- fake winreg


class FakeWinreg:
    HKEY_CURRENT_USER = 0x80000001
    HKEY_LOCAL_MACHINE = 0x80000002
    KEY_READ = 0x20019
    KEY_SET_VALUE = 0x0002
    KEY_ALL_ACCESS = 0xF003F
    KEY_WOW64_64KEY = 0x0100
    KEY_WOW64_32KEY = 0x0200
    REG_SZ = 1
    REG_DWORD = 4

    def __init__(self, spec: dict):
        self.keys: list = []           # [store, key lower, [[name, value]]]
        spec = spec or {}
        for s, k in spec.get("keys", []):
            self._key(_STORES[s], k, True)
        for s, k, n, v in spec.get("entries", []):
            self._put(_STORES[s], k, n, _val(v))
        self.deny = {self.HKEY_LOCAL_MACHINE if d == "m" else self.HKEY_CURRENT_USER
                     for d in spec.get("deny", [])}
        self.fail = [f.lower() for f in spec.get("fail", [])]

    def _store(self, hive, access):
        if hive == self.HKEY_CURRENT_USER:
            return 0
        return 2 if access & self.KEY_WOW64_32KEY else 1

    def _key(self, store, key, create=False):
        kl = key.lower()
        for row in self.keys:
            if row[0] == store and row[1] == kl:
                return row
        if create:
            row = [store, kl, []]
            self.keys.append(row)
            return row
        return None

    def _put(self, store, key, name, value):
        vals = self._key(store, key, True)[2]
        for slot in vals:
            if slot[0].lower() == name.lower():
                slot[1] = value
                return
        vals.append([name, value])

    class _Handle:
        def __init__(self, row, hive):
            self.row, self.hive = row, hive

        def __enter__(self):
            return self

        def __exit__(self, *a):
            return False

    def OpenKey(self, hive, key, reserved=0, access=0x20019):
        row = self._key(self._store(hive, access), key)
        if row is None:
            raise FileNotFoundError(2, "The system cannot find the file specified", None, 2)
        if access & self.KEY_SET_VALUE and hive in self.deny:
            raise PermissionError(13, "Access is denied", None, 5)
        return self._Handle(row, hive)

    def CreateKeyEx(self, hive, key, reserved=0, access=0x20019):
        if hive in self.deny:
            raise PermissionError(13, "Access is denied", None, 5)
        return self._Handle(self._key(self._store(hive, access), key, True), hive)

    def EnumValue(self, h, i):
        vals = h.row[2]
        if i >= len(vals):
            raise OSError(22, "No more data is available", None, 259)
        name, v = vals[i]
        return name, v, 4 if isinstance(v, int) else 1

    def QueryValueEx(self, h, name):
        for n, v in h.row[2]:
            if n.lower() == name.lower():
                return v, 4 if isinstance(v, int) else 1
        raise FileNotFoundError(2, "The system cannot find the file specified", None, 2)

    def SetValueEx(self, h, name, reserved, kind, value):
        if name.lower() in self.fail:
            raise PermissionError(13, "Access is denied", None, 5)
        vals = h.row[2]
        for slot in vals:
            if slot[0].lower() == name.lower():
                slot[1] = value
                return
        vals.append([name, value])

    def DeleteValue(self, h, name):
        vals = h.row[2]
        for i, (n, _v) in enumerate(vals):
            if n.lower() == name.lower():
                del vals[i]
                return
        raise FileNotFoundError(2, "The system cannot find the file specified", None, 2)

    def dump(self):
        return [[s, k, [[n, _json(v)] for n, v in vals]] for s, k, vals in self.keys]


_STORES = {"u": 0, "m64": 1, "m32": 2}


def _val(v):
    if isinstance(v, dict):
        b = bytes(v.get("bytes", []))
        return b if b else None
    if isinstance(v, int) and not isinstance(v, bool):
        return v if v >= 0 else 0
    return v


def _json(v):
    if isinstance(v, bytes):
        return {"bytes": list(v)}
    return v


# ------------------------------------------------- folder, env, real key


def _attrs(p, a):
    ctypes.windll.kernel32.SetFileAttributesW(str(p), a)


def wipe(d: Path):
    if d.exists():
        walk(d)
        shutil.rmtree(d, ignore_errors=True)


def build(req):
    if "dir" not in req:
        return
    d = Path(req["dir"])
    wipe(d)
    d.mkdir(parents=True, exist_ok=True)
    for rel, h, a in req.get("files", []):
        p = d / rel
        if h is None:
            p.mkdir(parents=True, exist_ok=True)
        else:
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(bytes.fromhex(h))
        if a:
            _attrs(p, a)


def walk(d: Path):
    out = []

    def into(p: Path):
        try:
            entries = list(os.scandir(p))
        except OSError:
            return
        for e in entries:
            q = Path(e.path)
            rel = str(q.relative_to(d)).replace("\\", "/")
            if q.is_dir():
                out.append([rel + "/", ""])
                into(q)
            else:
                try:
                    h = q.read_bytes().hex()
                except OSError:
                    h = "?"
                out.append([rel, h])
                _attrs(q, 0x80)
    into(d)
    out.sort()
    return out


def after(req):
    if "dir" not in req:
        return None
    d = Path(req["dir"])
    w = walk(d)
    wipe(d)
    return w


def real_seed(key, entries):
    import winreg
    real_drop()
    if not isinstance(entries, list):
        return
    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, key, 0, winreg.KEY_ALL_ACCESS) as k:
        for name, v in entries:
            if isinstance(v, str):
                winreg.SetValueEx(k, name, 0, winreg.REG_SZ, v)
            else:
                winreg.SetValueEx(k, name, 0, winreg.REG_DWORD, int(v or 0))


def real_drop():
    import winreg
    try:
        _delete_tree(winreg.HKEY_CURRENT_USER, SCRATCH)
    except OSError:
        pass


def _delete_tree(root, key):
    import winreg
    try:
        with winreg.OpenKey(root, key, 0, winreg.KEY_ALL_ACCESS) as k:
            while True:
                try:
                    sub = winreg.EnumKey(k, 0)
                except OSError:
                    break
                _delete_tree(root, key + "\\" + sub)
    except OSError:
        return
    winreg.DeleteKey(root, key)


def real_read_and_drop(key):
    import winreg
    out = []
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key) as k:
            i = 0
            while True:
                try:
                    n, v, _t = winreg.EnumValue(k, i)
                except OSError:
                    break
                out.append([n, _json(v)])
                i += 1
    except OSError:
        pass
    real_drop()
    return out


class Session:
    """Everything a question changes, put back on exit."""

    def __init__(self, req, mod=vulkan):
        self.req, self.mod = req, mod
        self.log: list[str] = []
        self.fake = None

    def __enter__(self):
        req = self.req
        build(req)
        self.old_env = {}
        for k, v in (req.get("env") or {}).items():
            self.old_env[k] = os.environ.get(k)
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
        self.old_mod = sys.modules.get("winreg")
        self.old_elev = wincrash.elevated
        self.old_key = self.mod.LAYER_KEY
        self.old_vkey = vulkan.LAYER_KEY
        if not req.get("live"):
            wincrash.elevated = lambda: bool(req.get("elevated", False))
            if req.get("real"):
                assert req["real"].startswith(SCRATCH)
                real_seed(req["real"], req.get("seed"))
                self.mod.LAYER_KEY = req["real"]
            else:
                self.fake = FakeWinreg(req.get("reg"))
                sys.modules["winreg"] = self.fake
        return self

    def __exit__(self, *a):
        sys.modules["winreg"] = self.old_mod
        wincrash.elevated = self.old_elev
        self.mod.LAYER_KEY = self.old_key
        vulkan.LAYER_KEY = self.old_vkey
        if self.req.get("real"):
            self.regs = real_read_and_drop(self.req["real"])
        else:
            self.regs = self.fake.dump() if self.fake else None
        for k, v in reversed(list(self.old_env.items())):
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
        self.files = after(self.req)
        return False


def pua(v):
    """A lone surrogate as the port holds it: U+100000 + (u - 0xD800)
    (a Rust string cannot hold one; see Divergences in PORTING.md)."""
    if isinstance(v, str):
        return "".join(chr(0x100000 + ord(c) - 0xD800) if 0xD800 <= ord(c) < 0xE000 else c for c in v)
    if isinstance(v, (list, tuple)):
        return [pua(x) for x in v]
    if isinstance(v, dict):
        return {k: pua(x) for k, x in v.items()}
    return v


def run(req, fn, mod=vulkan):
    with Session(req, mod) as s:
        try:
            r = {"ok": pua(fn(s.log.append))}
        except Exception as e:
            r = {"err": type(e).__name__}
    return {"ok": {"r": r, "log": pua(s.log), "reg": s.regs, "files": s.files}}


# ------------------------------------------------------------- questions

def _s(p):
    return None if p is None else str(p)


def _call(req, log):
    op = req["op"]
    x64 = req.get("x64", True)
    setup = Path(req.get("setup", ""))
    if op == "layer_dir":
        return str(vulkan.layer_dir())
    if op == "registrations":
        return [[str(p), v] for p, v in vulkan.registrations()]
    if op == "existing_registration":
        return _s(vulkan.existing_registration())
    if op == "registered_for":
        return _s(vulkan.registered_for(x64))
    if op == "manifest_x64":
        return vulkan.manifest_x64(Path(req["path"]))
    if op == "layer_name":
        return vulkan.layer_name(req["path"])
    if op == "is_ours":
        return vulkan.is_ours(Path(req["path"]))
    if op == "name_clash":
        return _s(vulkan.name_clash())
    if op == "machine_dir":
        return str(vulkan.machine_dir())
    if op == "machine_value":
        return _json(vulkan._machine_value(x64))
    if op == "machine_registered":
        return vulkan.machine_registered(x64)
    if op == "reaches_elevated":
        return vulkan.reaches_elevated(x64)
    if op == "foreign_machine":
        return vulkan._foreign_machine(x64)
    if op == "will_do":
        f, m = vulkan.will_do(x64)
        return [_s(f), m]
    if op == "machine_leftover":
        return vulkan.machine_leftover()
    if op == "install_layer":
        m, new = vulkan.install_layer(setup, log, req.get("also32", False))
        return [str(m), new]
    if op == "for_elevated":
        return vulkan._for_elevated(setup, Path(req["manifest"]), x64, log)
    if op == "unregister_machine":
        return vulkan.unregister_machine()
    if op == "unregister":
        return vulkan.unregister()
    if op == "cleanup_machine":
        return vulkan.cleanup_machine(req.get("games"))
    raise LookupError(op)


WRITES = {"install_layer", "for_elevated", "unregister_machine", "unregister", "cleanup_machine"}


def py_answer(req):
    if req.get("live"):
        assert req["op"] not in WRITES
    return run(req, lambda log: _call(req, log))


# -------------------------------------------------------------- fixtures

def _m64(name="VK_LAYER_reshade", lib=".\\ReShade64.dll"):
    return json.dumps({"file_format_version": "1.0.0", "layer": {
        "name": name, "type": "GLOBAL", "library_path": lib, "api_version": "1.3.0",
        "implementation_version": "1", "description": "crosire's ReShade",
        "functions": {"vkGetInstanceProcAddr": "ReShadeGetInstanceProcAddr"},
        "enable_environment": {"ENABLE_VK_LAYER_reshade": "1"},
        "disable_environment": {"DISABLE_VK_LAYER_reshade": "1"}}}, indent=4).encode()


def _xr():
    return json.dumps({"file_format_version": "1.0.0", "api_layer": {
        "name": "XR_APILAYER_reshade", "library_path": ".\\ReShade64.dll",
        "api_version": "1.0", "implementation_version": "1",
        "description": "crosire's ReShade", "disable_environment": "DISABLE_XR_APILAYER_reshade"}},
        indent=4).encode()


GOOD64 = _m64()
GOOD32 = _m64(lib=".\\ReShade32.dll")

# every shape a manifest can arrive in
SHAPES = {
    "good": None,
    "bom": b"\xef\xbb\xbf" + GOOD64,
    "utf16": GOOD64.decode().encode("utf-16"),
    "badutf8": b'{"layer": {"name": "\xff"}}',
    "truncated": GOOD64[:40],
    "empty": b"",
    "list": b"[1, 2, 3]",
    "str": b'"layer"',
    "num": b"5",
    "null": b"null",
    "layer5": b'{"layer": 5}',
    "layerlist": b'{"layer": [1]}',
    "layerstr": b'{"layer": "x"}',
    "layernull": b'{"layer": null}',
    "nolayer": b'{"file_format_version": "1.0.0"}',
    "emptyobj": b"{}",
    "unicode": json.dumps({"layer": {"name": "VK_\u00e7\u65e5\U0001f600",
                                     "description": "\u00f6\u00e9"}}, ensure_ascii=False).encode(),
    "numbers": b'{"layer": {"library_path": 3264, "n": [1.0, -0.0, 1e400, NaN, -Infinity, '
               b'123456789012345678901234567890, 1.5e-7, 2.5]}}',
    "dupkeys": b'{"layer": {"name": "a"}, "layer": {"name": "b", "library_path": "x32.dll"}, "z": 1}',
    "deep": b'{"layer": {"x": ' + b"[" * 60 + b"]" * 60 + b"}}",
    "toodeep": b"[" * 5000 + b"]" * 5000,
    "crlf": GOOD64.replace(b"\n", b"\r\n"),
    "ws": b"  \r\n\t" + GOOD64 + b"\n\n",
    "trailing": GOOD64 + b" x",
    "libslash": b'{"layer": {"library_path": "C:/foo/bar/ReShade32.dll"}}',
    "libtrail": b'{"layer": {"library_path": "C:\\\\foo\\\\"}}',
    "lib64": b'{"layer": {"library_path": "ReShade64.dll", "name": 7}}',
    "libnone": b'{"layer": {"library_path": null, "name": null}}',
    "libdict": b'{"layer": {"library_path": {"a": "64"}, "name": ["x"]}}',
    "libtrue": b'{"layer": {"library_path": true, "name": false}}',
    "big": b'{"layer": {"name": "VK_LAYER_reshade", "pad": "' + b"x" * 300000 + b'"}}',
    "ctrl": b'{"layer": {"name": "a\\u0000b\\n\\t\\"q\\\\"}}',
    "surrogate": b'{"layer": {"name": "\\udc80\\ud83d"}}',
}


def _zip(members: dict) -> bytes:
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as z:
        for n, data in members.items():
            z.writestr(n, data)
    return b"MZ fake setup stub\0" + buf.getvalue()


def _setup(shape64="good", shape32="good", drop=(), sub=""):
    m = {sub + vulkan.DLL: b"MZ64", sub + vulkan.DLL32: b"MZ32",
         sub + vulkan.MANIFEST: GOOD64 if SHAPES[shape64] is None else SHAPES[shape64],
         sub + vulkan.MANIFEST32: GOOD64 if SHAPES[shape32] is None else SHAPES[shape32],
         sub + "ReShade64_XR.json": _xr()}
    for k in drop:
        m.pop(sub + k, None)
    return _zip(m)


class Q:
    """One question's folder: absolute paths the registry names point at."""
    n = 0

    def __init__(self, base: Path):
        Q.n += 1
        self.d = base / f"q{Q.n}"
        self.local = self.d / "local"
        self.layer = self.local / "dlss5-autopilot" / "reshade-vulkan"
        self.pf = self.d / "pf"
        self.mdir = self.pf / "dlss5-autopilot" / "reshade-vulkan"
        self.files: list = []
        self.entries: list = []

    def file(self, p: Path, data: bytes = b"", attrs: int = 0):
        self.files.append([str(p.relative_to(self.d)), data.hex(), attrs])
        return p

    def folder(self, p: Path):
        self.files.append([str(p.relative_to(self.d)), None, 0])
        return p

    def reg(self, store, name, value, key=KEY):
        self.entries.append([store, key, str(name), value])

    def req(self, op, pf=True, deny=(), fail=(), **kw):
        entries = list(self.entries)
        if pf is True:
            entries.append(["m64", CURRENT, "ProgramFilesDir", str(self.pf)])
        elif pf is not None:
            entries.append(["m64", CURRENT, "ProgramFilesDir", pf])
        r = {"op": op, "dir": str(self.d), "files": list(self.files),
             "env": {"LOCALAPPDATA": str(self.local)},
             "reg": {"entries": entries, "deny": list(deny), "fail": list(fail)}}
        r.update(kw)
        return r


def _ours(q: Q, x32=True, name32="VK_LAYER_reshade32", files=True, store="u", m=False):
    """An earlier install of ours: files and registration."""
    d = q.mdir if m else q.layer
    if files:
        q.file(d / vulkan.DLL, b"MZ64")
        q.file(d / vulkan.MANIFEST, _m64())
        if x32:
            q.file(d / vulkan.DLL32, b"MZ32")
            q.file(d / vulkan.MANIFEST32, _m64(name=name32, lib=".\\ReShade32.dll"))
    q.reg(store if not m else "m64", d / vulkan.MANIFEST, 0)
    if x32:
        q.reg(store if not m else "m32", d / vulkan.MANIFEST32, 0)


def _foreign(q: Q, store, rel, data, value=0, exists=True):
    p = q.d / "foreign" / rel
    if exists:
        q.file(p, data)
    q.reg(store, p, value)
    return p


# Registry worlds the decisions are asked in.
def _worlds(base):
    def w(f):
        _worlds.list.append(f)
        return f
    _worlds.list = []

    w(lambda q: None)                                                   # nothing
    w(lambda q: _ours(q))
    w(lambda q: _ours(q, x32=False))
    w(lambda q: _ours(q, name32="VK_LAYER_reshade"))                  # the #31 clash
    w(lambda q: _ours(q, name32=""))
    w(lambda q: _ours(q, files=False))                                  # stale paths
    w(lambda q: (_ours(q), _ours(q, m=True)))
    w(lambda q: _ours(q, m=True))
    w(lambda q: (_ours(q, m=True, files=False)))
    w(lambda q: _foreign(q, "u", "ReShade/ReShade64.json", GOOD64))
    w(lambda q: _foreign(q, "u", "ReShade/ReShade64.json", GOOD64, value=1))
    w(lambda q: _foreign(q, "u", "ReShade/ReShade64.json", GOOD64, exists=False))
    w(lambda q: _foreign(q, "u", "ReShade/ReShade32.json", GOOD32))
    w(lambda q: _foreign(q, "u", "ReShade/reshade.json", b'{"layer": {"library_path": "rs.dll"}}'))
    w(lambda q: _foreign(q, "m64", "ProgramData/ReShade/ReShade64.json", GOOD64))
    w(lambda q: _foreign(q, "m32", "ProgramData/ReShade/ReShade32.json", GOOD32))
    w(lambda q: (_foreign(q, "m64", "ProgramData/ReShade/ReShade64.json", GOOD64),
                 _foreign(q, "m32", "ProgramData/ReShade/ReShade32.json", GOOD32)))
    w(lambda q: (_foreign(q, "m64", "PD/ReShade/ReShade64.json", GOOD64, value=2),
                 _foreign(q, "m32", "PD/ReShade/ReShade32.json", GOOD32, value=1)))
    w(lambda q: (_foreign(q, "u", "a/ReShade64.json", GOOD64),
                 _foreign(q, "m64", "a/ReShade64.json", GOOD64)))     # one row each
    w(lambda q: (_foreign(q, "u", "a/ReShade64.json", GOOD64),
                 _foreign(q, "m64", "A/RESHADE64.JSON", GOOD64, exists=False)))
    w(lambda q: (_foreign(q, "u", "RTSS/RTSSVkLayer64.json", GOOD64),
                 _foreign(q, "m64", "Steam/SteamOverlayVulkanLayer64.json", GOOD64)))
    w(lambda q: (_foreign(q, "u", "x/ReShade64.json", GOOD64, value=1), _ours(q)))
    w(lambda q: (_foreign(q, "u", "y/ReShade32.json", GOOD32), _ours(q, x32=False)))
    w(lambda q: (_foreign(q, "m64", "z/ReShade64.json", GOOD64), _ours(q, x32=False)))
    w(lambda q: (_foreign(q, "u", "z/ReShade64.json", GOOD64), _ours(q, m=True)))

    def odd_values(q):
        for i, v in enumerate(["0", "", {"bytes": [0, 0, 0, 0]}, {"bytes": []}, None, ["0"],
                               4294967295, 2 ** 40, 0]):
            _foreign(q, "u", f"odd{i}/ReShade64.json", GOOD64, value=v)
        for i, v in enumerate([None, "0", 0]):
            _foreign(q, "m64", f"modd{i}/ReShade64.json", GOOD64, value=v)
    w(odd_values)

    def odd_names(q):
        d = q.d / "foreign"
        q.file(d / "rel" / "ReShade64.json", GOOD64)
        q.reg("u", "relative\\ReShade64.json", 0)
        q.reg("u", str(d / "rel" / "ReShade64.json").replace("\\", "/"), 0)
        q.reg("u", str(d / "rel" / "ReShade64.json").upper(), 0)
        q.reg("u", str(d / "rel" / "." / "ReShade64.json"), 0)
        q.reg("u", str(d / "rel") + "\\\\ReShade64.json", 0)
        q.reg("u", str(d / "rel" / "ReShade64.json") + " ", 0)
        q.reg("u", str(d / "rel" / "ReShade64.dll"), 0)
        q.reg("u", str(d / "rel" / "ReShade64.json.bak"), 0)
        q.reg("u", "", 0)
        q.reg("u", "reshade.json", 0)
        q.reg("u", "C:", 0)
        q.reg("u", "\\\\?\\" + str(d / "rel" / "ReShade64.json"), 0)
        q.file(d / "\u00e7\u65e5" / "ReShade\u00c764.json", GOOD32)
        q.reg("u", d / "\u00e7\u65e5" / "ReShade\u00c764.json", 0)
        q.folder(d / "dir.reshade.json")
        q.reg("u", d / "dir.reshade.json", 0)
        q.file(d / "re" / "MyReShadeLayer.JSON", b"{}")
        q.reg("u", d / "re" / "MyReShadeLayer.JSON", 0)
    w(odd_names)

    def shapes(q):
        for i, (k, data) in enumerate(SHAPES.items()):
            if data is None or k == "big":
                continue
            _foreign(q, "u", f"s{i}/ReShade.json", data)
            _foreign(q, "m64", f"m{i}/ReShade.json", data)
    w(shapes)
    return _worlds.list


ALL_OPS = ["registrations", "existing_registration", "registered_for", "name_clash",
           "machine_dir", "machine_value", "machine_registered", "reaches_elevated",
           "foreign_machine", "will_do", "machine_leftover"]


def requests(base: Path, games):
    yield from _live()
    base = Path(base)
    worlds = _worlds(base)
    # every decision, in every world, both architectures, elevated or not
    for world in worlds:
        for op in ALL_OPS:
            for x64 in (True, False):
                for elevated in (False, True):
                    if op in ("registrations", "existing_registration", "name_clash",
                              "machine_dir", "machine_leftover") and (not x64 or elevated):
                        continue
                    q = Q(base)
                    world(q)
                    yield q.req(op, x64=x64, elevated=elevated)
    # the install and the uninstall, in every world
    for world in worlds:
        for also32, elevated, deny in itertools.product((False, True), (False, True), ((), ("m",))):
            q = Q(base)
            world(q)
            q.file(q.d / "setup.exe", _setup())
            yield q.req("install_layer", setup=str(q.d / "setup.exe"), also32=also32,
                        elevated=elevated, deny=deny)
        for op in ("unregister", "unregister_machine"):
            for deny in ((), ("m",), ("u", "m")):
                q = Q(base)
                world(q)
                yield q.req(op, deny=deny)
        for games_v in (None, [], ["g"], {}, 0, 1, "", "x", {"a": 1}, False, True):
            for elevated in (False, True):
                q = Q(base)
                world(q)
                yield q.req("cleanup_machine", games=games_v, elevated=elevated)
    # every manifest shape through _place, 64- and 32-bit, both lists
    for shape in SHAPES:
        for also32, elevated in itertools.product((False, True), (False, True)):
            q = Q(base)
            q.file(q.d / "setup.exe", _setup(shape, shape))
            yield q.req("install_layer", setup=str(q.d / "setup.exe"), also32=also32, elevated=elevated)
        q = Q(base)
        q.file(q.d / "setup.exe", _setup("good", shape))
        yield q.req("install_layer", setup=str(q.d / "setup.exe"), also32=True, elevated=True)
    # broken setups, missing members, files in the way
    setups = [("nozip", b"MZ not a zip at all"), ("empty", b""),
              ("no32dll", _setup(drop=[vulkan.DLL32])), ("no32json", _setup(drop=[vulkan.MANIFEST32])),
              ("no64dll", _setup(drop=[vulkan.DLL])), ("no64json", _setup(drop=[vulkan.MANIFEST])),
              ("sub", _setup(sub="ReShade/x64/")), ("upper", _zip({"RESHADE64.DLL": b"a", "reshade64.JSON": GOOD64,
                                                                  "ReShade32.dll": b"b", "x/ReShade32.json": GOOD32}))]
    for name, data in setups:
        for also32, elevated in itertools.product((False, True), (False, True)):
            q = Q(base)
            q.file(q.d / "setup.exe", data)
            yield q.req("install_layer", setup=str(q.d / "setup.exe"), also32=also32, elevated=elevated)
    for also32 in (False, True):
        q = Q(base)
        yield q.req("install_layer", setup=str(q.d / "missing.exe"), also32=also32)
    blockers = [
        ("layer dir is a file", lambda q: q.file(q.local / "dlss5-autopilot", b"x")),
        ("dll read-only", lambda q: q.file(q.layer / vulkan.DLL, b"old", 0x1)),
        ("dll32 read-only", lambda q: q.file(q.layer / vulkan.DLL32, b"old", 0x1)),
        ("manifest read-only", lambda q: q.file(q.layer / vulkan.MANIFEST, b"old", 0x1)),
        ("manifest32 read-only", lambda q: q.file(q.layer / vulkan.MANIFEST32, b"old", 0x1)),
        ("manifest hidden", lambda q: q.file(q.layer / vulkan.MANIFEST, b"old", 0x2)),
        ("manifest is a folder", lambda q: q.folder(q.layer / vulkan.MANIFEST)),
        ("pf is a file", lambda q: q.file(q.pf, b"x")),
        ("machine dll read-only", lambda q: q.file(q.mdir / vulkan.DLL, b"old", 0x1)),
        ("machine manifest32 is a folder", lambda q: q.folder(q.mdir / vulkan.MANIFEST32)),
    ]
    for _label, block in blockers:
        for also32, elevated in itertools.product((False, True), (False, True)):
            q = Q(base)
            block(q)
            q.file(q.d / "setup.exe", _setup())
            yield q.req("install_layer", setup=str(q.d / "setup.exe"), also32=also32, elevated=elevated)
    # HKCU refuses: the RuntimeError branch
    for fail in ("64", "32"):
        for also32 in (False, True):
            q = Q(base)
            q.file(q.d / "setup.exe", _setup())
            name = q.layer / (vulkan.MANIFEST if fail == "64" else vulkan.MANIFEST32)
            yield q.req("install_layer", setup=str(q.d / "setup.exe"), also32=also32, fail=[str(name)])
            yield q.req("install_layer", setup=str(q.d / "setup.exe"), also32=also32, deny=["u"])
    # _for_elevated on its own
    for x64, elevated, deny in itertools.product((True, False), (True, False), ((), ("m",))):
        for mname in (vulkan.MANIFEST, vulkan.MANIFEST32, "Other.json"):
            q = Q(base)
            q.file(q.d / "setup.exe", _setup())
            yield q.req("for_elevated", setup=str(q.d / "setup.exe"), manifest=str(q.layer / mname),
                        x64=x64, elevated=elevated, deny=deny)
    # ProgramFilesDir: absent, odd types, relative - for the questions that write nothing
    for pf in (None, "", 0, 5, ["a", "b"], {"bytes": [1, 2]}, {"bytes": []}, "relative\\pf", "C:",
               "C:/x//y/", "\\\\server\\share", "D:\\Programme"):
        for op in ("machine_dir", "machine_value", "machine_leftover", "machine_registered", "is_ours"):
            q = Q(base)
            _ours(q)
            mdir = vulkan.Path(str(pf)) / "dlss5-autopilot" / "reshade-vulkan" if isinstance(pf, str) and pf else None
            if mdir is not None:
                q.entries.append(["m64", KEY, str(mdir / vulkan.MANIFEST), 0])
            yield q.req(op, pf=pf, path=str(mdir / "x.json") if mdir else "C:\\Program Files\\dlss5-autopilot\\reshade-vulkan\\x.json")
    # is_ours, manifest_x64, layer_name on paths
    q = Q(base)
    _ours(q)
    _ours(q, m=True)
    paths = [q.layer / vulkan.MANIFEST, q.layer / "missing.json", q.mdir / vulkan.MANIFEST32,
             str(q.layer / vulkan.MANIFEST).upper(), str(q.layer / vulkan.MANIFEST).replace("\\", "/"),
             q.layer / ".." / "reshade-vulkan" / vulkan.MANIFEST, q.layer, q.local / "x.json", "x.json", "",
             "C:\\", "C:", q.layer / "sub" / "a.json", "\\\\?\\" + str(q.layer / vulkan.MANIFEST),
             "a\0b"]
    for p in paths:
        for op in ("is_ours", "manifest_x64", "layer_name"):
            yield q.req(op, path=str(p))
    for i, (k, data) in enumerate(SHAPES.items()):
        q = Q(base)
        for nm in ("ReShade32.json", "ReShade64.json", "plain.json", "x"):
            p = q.d / f"s{i}" / nm
            q.file(p, GOOD64 if data is None else data)
            for op in ("manifest_x64", "layer_name"):
                yield q.req(op, path=str(p))
    # env: LOCALAPPDATA unset or empty (layer_dir falls back to home / ".")
    for env in ({"LOCALAPPDATA": None}, {"LOCALAPPDATA": ""}, {"LOCALAPPDATA": "C:/x//y/"},
                {"LOCALAPPDATA": "\u00e7\u65e5"}):
        for op in ("layer_dir", "name_clash", "registrations"):
            q = Q(base)
            r = q.req(op)
            r["env"] = env
            yield r
    yield from _real(base)


def _real(base):
    """The real HKCU, under the scratch key only, never elevated."""
    key = SCRATCH + r"\ImplicitLayers"
    for seeded in ("none", "ours", "foreign", "foreign-off", "clash"):
        for op, also32 in (("install_layer", False), ("install_layer", True), ("unregister", False),
                           ("registrations", False), ("registered_for", False), ("will_do", False),
                           ("existing_registration", False), ("name_clash", False)):
            q = Q(base)
            seed = []
            if seeded in ("ours", "clash"):
                _ours(q, name32="VK_LAYER_reshade" if seeded == "clash" else "VK_LAYER_reshade32")
                seed = [[e[2], e[3]] for e in q.entries]
            elif seeded.startswith("foreign"):
                p = _foreign(q, "u", "RS/ReShade64.json", GOOD64)
                seed = [[str(p), 1 if seeded.endswith("off") else 0], ["C:\\nope\\ReShade32.json", 0],
                        [str(p) + ".txt", "0"]]
            q.entries = []
            q.file(q.d / "setup.exe", _setup())
            r = q.req(op, setup=str(q.d / "setup.exe"), also32=also32, x64=not also32)
            del r["reg"]
            r["real"] = key
            r["seed"] = seed
            r["elevated"] = False
            yield r


def _live():
    """This machine's own lists, read only."""
    for op in ALL_OPS:
        for x64 in (True, False):
            yield {"op": op, "live": True, "x64": x64}
    yield {"op": "layer_dir", "live": True}
    found = []
    for p, _v in vulkan.registrations():
        found.append(str(p))
    for hive_key in (r"Software\Khronos\Vulkan\ImplicitLayers",):
        import winreg
        for hive, view in ((winreg.HKEY_LOCAL_MACHINE, winreg.KEY_WOW64_64KEY),
                           (winreg.HKEY_LOCAL_MACHINE, winreg.KEY_WOW64_32KEY),
                           (winreg.HKEY_CURRENT_USER, 0)):
            try:
                with winreg.OpenKey(hive, hive_key, 0, winreg.KEY_READ | view) as k:
                    i = 0
                    while True:
                        try:
                            found.append(winreg.EnumValue(k, i)[0])
                        except OSError:
                            break
                        i += 1
            except OSError:
                pass
    for p in dict.fromkeys(found):
        for op in ("is_ours", "manifest_x64", "layer_name"):
            yield {"op": op, "live": True, "path": p}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
class _InUse(Exception):
    """The port's reworded PermissionError. The answer is the class name
    only, and a real PermissionError would be caught by install_layer's
    `except OSError` and turned into "Could not register"."""


_InUse.__name__ = "PermissionError"


def _place_fixed(setup_exe, d, dll, manifest):
    """vulkan-in-use + vulkan-manifest: core/'s _place with a PermissionError
    on extraction said as openxr says it, and every rewrite failure left
    as the setup wrote it."""
    from core import net
    try:
        net.extract_one(setup_exe, dll, d / dll)
        net.extract_one(setup_exe, manifest, d / manifest)
    except PermissionError as e:
        raise _InUse(f"{dll} is in use by a running Vulkan or OpenXR program - "
                     f"close it and install again ({e})") from e
    try:
        data = json.loads((d / manifest).read_text(encoding="utf8"))
        layer = data.setdefault("layer", {})
        layer["library_path"] = f".\\{dll}"
        if manifest == vulkan.MANIFEST32:
            layer["name"] = vulkan.LAYER_NAME32
        (d / manifest).write_text(json.dumps(data, indent=2), encoding="utf8")
    except Exception:
        pass
    return d / manifest


def _registrations_fixed():
    """vulkan-dedup: core/'s registrations, one row per file whatever the
    separators."""
    out = []
    import winreg
    seen = set()
    for hive, key, view in vulkan._hives():
        try:
            with winreg.OpenKey(hive, key, 0, winreg.KEY_READ | view) as k:
                i = 0
                while True:
                    try:
                        name, val, _type = winreg.EnumValue(k, i)
                    except OSError:
                        break
                    i += 1
                    if "reshade" in name.lower() and name.lower().endswith(".json"):
                        p = Path(name)
                        val = val if isinstance(val, int) else 1
                        k2 = (name.lower().replace("/", "\\"), val)
                        if p.is_file() and k2 not in seen:
                            seen.add(k2)
                            out.append((p, val))
        except OSError:
            continue
    return out


def py_fixed(req):
    if req.get("live"):
        return None
    old = vulkan._place, vulkan.registrations
    vulkan._place, vulkan.registrations = _place_fixed, _registrations_fixed
    try:
        ans = py_answer(req)
    finally:
        vulkan._place, vulkan.registrations = old
    if req.get("op") in ("registrations", "existing_registration"):
        fid = "vulkan-dedup"
    elif ans["ok"]["r"].get("err") == "PermissionError":
        fid = "vulkan-in-use"
    else:
        fid = "vulkan-manifest"
    return {"id": fid, "ans": ans}
