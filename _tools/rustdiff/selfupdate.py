r"""core/selfupdate.py against the port: the PE check, SHA256SUMS parsing,
the swap script's text, old_build, the cleaned environment (#136), the
staging folder's life (mkdtemp, prune, rmtree with read-only files), fetch()
end to end on a fake network (one-file and one-folder zips, a plain .exe,
archive traversal #79, hash pins, wrong-shaped release JSON), settle()
(#450), and what apply_and_restart would start - never started.

Nothing touches the real exe: sys.frozen/sys.executable point at a file in
the scratch folder, tempfile.tempdir and prefs.FILE too, and Popen/os._exit
are recorders. The random part of a staging folder name is blanked.
"""
from __future__ import annotations

import hashlib
import io
import json
import os
import re
import stat
import sys
import tempfile
import time
import types
import zipfile
from pathlib import Path

from core import prefs, selfupdate, update

from . import make_pe
from . import net as rnet
from .net import E, _ok, _x

# Deliberate divergence (rust/PORTING.md): the Rust build updates only to
# the release asset RUST_ASSET. Every fetch question is asked twice: "fetch"
# is Python's own _fetch on both sides (it takes the first .zip, else the
# first .exe), "fetch_rs" is the Rust build's fetch_rs, answered here by the
# same _fetch run over a release that lists only RUST_ASSET and the hash
# list, its hash looked up under RUST_ASSET. The release fixtures that carry
# both builds show each side taking its own (the "calls" say which URL).
RUST_ASSET = "DLSS5-Autopilot-rs.exe"

_RANDOM = re.compile(r"dlss5-autopilot-update-[a-z0-9_]{8}")
BUILTIN = {"TypeError", "AttributeError", "KeyError", "ValueError", "IndexError", "OverflowError"}
MB = 1024 * 1024


class _Exit(BaseException):
    pass


def _clear(d: Path):
    for root, _dirs, files in os.walk(d):
        for f in files:
            try:
                os.chmod(Path(root) / f, stat.S_IWRITE | stat.S_IREAD)
            except OSError:
                pass


def py_answer(req: dict):
    op = req["op"]
    d = Path(req["dir"])
    rec: dict = {}

    def fn():
        for it in req.get("setup", []):
            if it.get("ro"):
                os.chmod(d / it["path"], stat.S_IREAD)
        for it in req.get("setup", []):
            if "dage" in it:
                t = time.time() - it["dage"]
                os.utime(d / it["path"], (t, t))
        if op == "is_win64_pe":
            return selfupdate._is_win64_pe(d / req["path"])
        if op == "expected_hash":
            return selfupdate._expected_hash(req["sums"], req["name"])
        if op == "swap_script":
            return selfupdate.swap_script(Path(req["current"]), Path(req["new_exe"]))
        if op == "old_build":
            return [str(p) for p in selfupdate.old_build(Path(req["current"]))]
        if op in ("clean_env", "environ"):
            if req.get("chdir"):
                here = os.getcwd()
                os.chdir(req["chdir"])
                os.chdir(here)
            env = req.get("setenv") or {}
            for k, v in env.items():
                os.environ[k] = v
            try:
                got = selfupdate.clean_env() if op == "clean_env" else dict(os.environ)
            finally:
                for k in env:
                    os.environ.pop(k, None)
            return sorted([k, v] for k, v in got.items())
        if op == "gettempdir_default":
            return tempfile._get_default_tempdir()
        if op == "mkdtemp":
            return tempfile.mkdtemp(prefix=req["prefix"])
        if op == "rmtree":
            import shutil
            return shutil.rmtree(d / req["path"], ignore_errors=req.get("ignore", False))
        if op == "prune":
            return selfupdate._prune_old_staging(req.get("max_age", 86400))
        if op == "fetch":
            return str(selfupdate.fetch())
        if op == "fetch_rs":
            real, eh = selfupdate.net.json_get, selfupdate._expected_hash

            def only_rust(url, *a, **k):
                r = real(url, *a, **k)
                if isinstance(r, dict):
                    r = dict(r, assets=[x for x in r.get("assets", []) if isinstance(x, dict)
                                        and x.get("name") in (RUST_ASSET, "SHA256SUMS.txt")])
                return r
            selfupdate.net.json_get = only_rust
            selfupdate._expected_hash = lambda sums, name: eh(sums, RUST_ASSET)
            try:
                return str(selfupdate.fetch())
            finally:
                selfupdate.net.json_get, selfupdate._expected_hash = real, eh
        if op == "settle":
            return [str(p) for p in selfupdate.settle(req.get("version", ""))]
        if op == "prepare_restart":
            def popen(args, **kw):
                rec.update(args=args, creationflags=kw.get("creationflags"), cwd=kw.get("cwd"),
                           close_fds=kw.get("close_fds"), env=sorted([k, v] for k, v in kw["env"].items()))

            def _exit(code):
                raise _Exit()
            # prepare_restart is the batch-file way: the in-place swap that
            # comes first (Rust swap_in_place, outside prepare_restart) is
            # left out on both sides
            saved = selfupdate.subprocess, selfupdate.os, selfupdate._swap_in_place
            selfupdate.subprocess = types.SimpleNamespace(Popen=popen)
            selfupdate.os = types.SimpleNamespace(environ=os.environ, _exit=_exit)
            selfupdate._swap_in_place = lambda current, new: None
            try:
                selfupdate.apply_and_restart(Path(req["new_exe"]))
            except _Exit:
                pass
            finally:
                selfupdate.subprocess, selfupdate.os, selfupdate._swap_in_place = saved
            return rec
        raise AssertionError(op)

    saved = (tempfile.tempdir, prefs.FILE, getattr(sys, "frozen", None), sys.executable)
    tempfile.tempdir = req.get("tmp")
    prefs.FILE = d / "settings.json"
    prefs._good.clear()
    if req.get("exe"):
        sys.frozen = True
        sys.executable = req["exe"]
    elif hasattr(sys, "frozen"):
        del sys.frozen
    try:
        out = rnet.run(req, fn)
    finally:
        tempfile.tempdir, prefs.FILE = saved[0], saved[1]
        prefs._good.clear()
        if saved[2] is None:
            if hasattr(sys, "frozen"):
                del sys.frozen
        else:
            sys.frozen = saved[2]
        sys.executable = saved[3]
        if d.exists():
            _clear(d)
    if out.get("err") in BUILTIN:
        out["msg"] = None
    if op == "fetch_rs" and isinstance(out.get("msg"), str):
        out["msg"] = out["msg"].replace("does not list dlss5-autopilot.exe", f"does not list {RUST_ASSET}")
    return json.loads(_RANDOM.sub("dlss5-autopilot-update-RANDOM", json.dumps(out)))


# ----------------------------------------------------------------- fixtures

def t(path, data, **kw):
    if isinstance(data, bytes):
        return {"path": path, "hex": data.hex(), **kw}
    return {"path": path, "text": data, **kw}


def zbytes(members: list) -> bytes:
    """members: (name, bytes) or (name, None) for a folder entry."""
    b = io.BytesIO()
    with zipfile.ZipFile(b, "w", zipfile.ZIP_DEFLATED) as z:
        for n, data in members:
            if data is None:
                z.writestr(zipfile.ZipInfo(n), b"")
            else:
                z.writestr(n, data)
    return b.getvalue()


def requests(base: Path, games: list[Path]):
    n = 0

    def d():
        nonlocal n
        n += 1
        return str(base / f"r{n}")

    pe_dir = base / "_pe"
    pe64 = make_pe(pe_dir / "big64.exe", pad=4 * MB + 100).read_bytes()
    pe64_small = make_pe(pe_dir / "small64.exe", pad=MB).read_bytes()
    pe32 = make_pe(pe_dir / "big32.exe", bits=32, pad=4 * MB + 100).read_bytes()
    tiny64 = make_pe(pe_dir / "tiny64.exe").read_bytes()

    # ---- the PE check
    arm = bytearray(tiny64)
    arm[0x44:0x46] = (0xAA64).to_bytes(2, "little")
    far = bytearray(tiny64[:0x40])
    far[0x3C:0x40] = (0xFFFFFFFF).to_bytes(4, "little")
    sig = bytearray(tiny64)
    sig[0x40:0x44] = b"PX\0\0"
    for data in (tiny64, pe32[:4096], b"MZ" + bytes(62), bytes(arm), bytes(far), bytes(sig), tiny64[:0x40],
                 tiny64[:0x45], tiny64[:0x46], b"", b"ZM" + tiny64[2:], tiny64[:0x3F]):
        yield {"op": "is_win64_pe", "dir": d(), "path": "x.exe", "setup": [t("x.exe", data)]}
    yield {"op": "is_win64_pe", "dir": d(), "path": "missing.exe"}
    yield {"op": "is_win64_pe", "dir": d(), "path": "dir.exe", "setup": [{"path": "dir.exe", "dir": True}]}

    # ---- SHA256SUMS
    H = "AB" * 32
    for sums in (f"{H}  dlss5-autopilot.exe\n", f"{H} *dlss5-autopilot.exe", f"{H}  dist\\dlss5-autopilot.exe\r\n",
                 f"{H}  dist/dlss5-autopilot.exe", f"x  other.exe\n{H}  dlss5-autopilot.exe",
                 f"{H}  old-dlss5-autopilot.exe\nCD  dlss5-autopilot.exe", f"{H}", "", "  \n\n",
                 f"\u00c9{H}  dlss5-autopilot.exe", f"{H}\u3000dlss5-autopilot.exe", f"{H}\x1cdlss5-autopilot.exe",
                 f"{H}  dlss5-autopilot.exe.sig", f"{H}  **dlss5-autopilot.exe", f"a b dlss5-autopilot.exe",
                 f"{H}\u2028dlss5-autopilot.exe", f"\u0130X  dlss5-autopilot.exe"):
        for name in ("dlss5-autopilot.exe", "DLSS5-autopilot.exe"):
            yield {"op": "expected_hash", "dir": d(), "sums": sums, "name": name}

    # ---- the swap script and the old build's place
    for cur in ("C:\\Apps\\dlss5-autopilot.exe", "C:/Apps/x.exe", "D:\\a b\\tool", "app.exe", "C:\\a\\.exe",
                "C:\\a\\app.", "C:\\a\\app.tar.exe", "C:\\", "\\\\srv\\share\\x.exe", "C:\\a\\b\\"):
        yield {"op": "old_build", "dir": d(), "current": cur}
        for staged in ("tmp\\dlss5-autopilot-update-abcdefgh\\dlss5-autopilot.exe", "tmp\\other\\new.exe",
                       "tmp\\DLSS5-AUTOPILOT-UPDATE-x\\a.exe"):
            for internal in (False, True):
                dd = d()
                setup = [t(staged, b"MZ")]
                if internal:
                    setup.append({"path": str(Path(staged).parent / "_internal"), "dir": True})
                yield {"op": "swap_script", "dir": dd, "current": cur, "new_exe": str(Path(dd) / staged), "setup": setup}

    # ---- the environment (#136)
    for env in ({}, {"_PYI_APPLICATION_HOME_DIR": "C:\\x", "_pyi_lower": "y", "PYINSTALLER_RESET_ENVIRONMENT": "0",
                     "MixedCase_Var": "z\u00e9", "_PYIX": "keep", "X_PYI_": "keep"}):
        for op in ("clean_env", "environ"):
            yield {"op": op, "dir": d(), "setenv": env}
            # a folder made current on another drive adds a hidden "=D:" entry
            for drive in ("D:\\", "E:\\", "C:\\Windows"):
                if os.path.isdir(drive):
                    yield {"op": op, "dir": d(), "setenv": env, "chdir": drive}
    yield {"op": "gettempdir_default", "dir": d()}

    # ---- staging folders
    dd = d()
    yield {"op": "mkdtemp", "dir": dd, "tmp": str(Path(dd) / "tmp"), "prefix": selfupdate.PREFIX,
           "setup": [{"path": "tmp", "dir": True}]}
    dd = d()
    yield {"op": "mkdtemp", "dir": dd, "tmp": str(Path(dd) / "missing"), "prefix": selfupdate.PREFIX}
    tree = [t("t/a.txt", "a"), t("t/sub/b.txt", "b"), t("t/sub/deeper/c.txt", "c"), {"path": "t/empty", "dir": True},
            t("t/z.txt", "z")]
    for ro in (None, "t/sub/b.txt", "t/z.txt", "t/a.txt"):
        for ignore in (False, True):
            setup = [dict(it, ro=True) if it["path"] == ro else it for it in tree]
            yield {"op": "rmtree", "dir": d(), "path": "t", "ignore": ignore, "setup": setup}
    for ignore in (False, True):
        yield {"op": "rmtree", "dir": d(), "path": "missing", "ignore": ignore}
        yield {"op": "rmtree", "dir": d(), "path": "f.txt", "ignore": ignore, "setup": [t("f.txt", "x")]}
    P = selfupdate.PREFIX
    staging = [t(f"tmp/{P}old11111/a.exe", b"MZ"), {"path": f"tmp/{P}old11111", "dir": True, "dage": 2 * 86400},
               t(f"tmp/{P}fresh222/a.exe", b"MZ"), {"path": f"tmp/{P}fresh222", "dir": True, "dage": 3600},
               t(f"tmp/{P}file3333", "x", age=3 * 86400),
               t("tmp/other-old/a.exe", b"MZ"), {"path": "tmp/other-old", "dir": True, "dage": 9 * 86400},
               t(f"tmp/{P.upper()}UPPER444/a.exe", b"MZ"), {"path": f"tmp/{P.upper()}UPPER444", "dir": True, "dage": 2 * 86400},
               t(f"tmp/{P}ro555555/sub/x.dll", b"MZ", ro=True), t(f"tmp/{P}ro555555/y.dll", b"MZ"),
               {"path": f"tmp/{P}ro555555", "dir": True, "dage": 2 * 86400},
               {"path": f"tmp/{P}empty666", "dir": True, "dage": 86400 + 100}]
    for max_age in (86400, 10, 10 ** 9):
        dd = d()
        yield {"op": "prune", "dir": dd, "tmp": str(Path(dd) / "tmp"), "max_age": max_age, "setup": staging}

    # ---- fetch
    API = update.API
    Z = "https://github.com/x/releases/download/v9/dlss5-autopilot.zip"
    X = "https://github.com/x/releases/download/v9/dlss5-autopilot.exe"
    S = "https://github.com/x/releases/download/v9/SHA256SUMS.txt"

    def rel(*assets, tag="v9.9.9"):
        r = {"tag_name": tag, "assets": [{"name": nm, "browser_download_url": u} for nm, u in assets]}
        if tag is None:
            del r["tag_name"]
        return rnet._ok(json.dumps(r))

    def sha(b):
        return hashlib.sha256(b).hexdigest()

    onefile = zbytes([("dlss5-autopilot.exe", pe64), ("README.txt", b"r")])
    folder = zbytes([("dlss5-autopilot/", None), ("dlss5-autopilot/dlss5-autopilot.exe", pe64_small),
                     ("dlss5-autopilot/_internal/", None), ("dlss5-autopilot/_internal/python313.dll", bytes(3 * MB + 512 * 1024)),
                     ("dlss5-autopilot/_internal/sub/x.pyd", b"pyd"), ("dlss5-autopilot/_internal/base_library.zip", b"z")])
    folder_flat = zbytes([("dlss5-autopilot.exe", pe64_small), ("_internal/python313.dll", bytes(3 * MB + 512 * 1024))])
    folder_small = zbytes([("dlss5-autopilot.exe", pe64_small), ("_internal/a.dll", b"a")])
    traversal = zbytes([("dlss5-autopilot.exe", pe64_small), ("_internal/../../evil.dll", bytes(10)),
                        ("_internal/ok.dll", bytes(4 * MB))])
    absolute = zbytes([("dlss5-autopilot.exe", pe64_small), ("_internal/C:/evil.dll", bytes(10))])
    noexe = zbytes([("README.txt", b"r")])
    exe32 = zbytes([("dlss5-autopilot.exe", pe32)])
    small = zbytes([("dlss5-autopilot.exe", pe64_small)])
    nested = zbytes([("a/b/Dlss5-Autopilot.EXE", pe64), ("a/b/c/_internal/x.dll", b"x")])
    twoexe = zbytes([("first.exe", pe64), ("second.exe", tiny64)])
    sums_ok = f"{sha(pe64)}  dlss5-autopilot.exe\n"
    zips = {"onefile": onefile, "folder": folder, "folder_flat": folder_flat, "folder_small": folder_small,
            "traversal": traversal, "absolute": absolute, "noexe": noexe, "exe32": exe32, "small": small,
            "nested": nested, "twoexe": twoexe, "notzip": b"PK\x03\x04 broken", "html": b"<html>"}

    def fetch_req(net, setup=()):
        for op in ("fetch", "fetch_rs"):
            dd = d()
            yield {"op": op, "dir": dd, "tmp": str(Path(dd) / "tmp"), "net": net,
                   "setup": [{"path": "tmp", "dir": True}, *setup]}

    for name, zb in zips.items():
        yield from fetch_req({API: rel(("dlss5-autopilot.zip", Z)), Z: _ok(hx=zb.hex())})
        yield from fetch_req({API: rel(("dlss5-autopilot.zip", Z), ("SHA256SUMS.txt", S)), Z: _ok(hx=zb.hex()),
                         S: _ok(sums_ok)})
    for sums in (sums_ok, sums_ok.upper(), f"{'0' * 64}  dlss5-autopilot.exe", "nothing here",
                 f"{sha(pe64)} *dist/dlss5-autopilot.exe\r\n", "\xff\xfe"):
        yield from fetch_req({API: rel(("dlss5-autopilot.zip", Z), ("SHA256SUMS.txt", S)), Z: _ok(hx=onefile.hex()),
                         S: _ok(sums)})
    for exc in (E("HTTPError", "Not Found", code=404), E("HTTPError", "Unavailable", code=503),
                E("URLError", reason=E("gaierror", "getaddrinfo failed", errno=11001))):
        yield from fetch_req({API: rel(("dlss5-autopilot.zip", Z), ("SHA256SUMS.txt", S)), Z: _ok(hx=onefile.hex()),
                         S: _x(exc)})
    # a plain .exe asset; a zip wins over it
    yield from fetch_req({API: rel(("dlss5-autopilot.exe", X), ("SHA256SUMS.txt", S)), X: _ok(hx=pe64.hex()),
                     S: _ok(sums_ok)})
    yield from fetch_req({API: rel(("dlss5-autopilot.exe", X)), X: _ok(hx=pe64_small.hex())})
    yield from fetch_req({API: rel(("x.exe", X), ("y.zip", Z)), X: _ok(hx=pe64_small.hex()), Z: _ok(hx=onefile.hex())})
    # releases that carry both builds: Python takes its zip, Rust its own .exe
    R = f"https://github.com/x/releases/download/v9/{RUST_ASSET}"
    PZ = "https://github.com/x/releases/download/v9/DLSS5-Autopilot-v9.9.9-win64.zip"
    both = f"{sha(pe64)}  dist/dlss5-autopilot.exe\n{sha(pe64)}  DLSS5-Autopilot-v9.9.9-win64.zip\n"
    rs_sum = f"{sha(pe64)}  {RUST_ASSET}\n"
    for assets in ((("DLSS5-Autopilot-v9.9.9-win64.zip", PZ), (RUST_ASSET, R), ("SHA256SUMS.txt", S)),
                   ((RUST_ASSET, R), ("DLSS5-Autopilot-v9.9.9-win64.zip", PZ), ("SHA256SUMS.txt", S)),
                   ((RUST_ASSET, R), ("dlss5-autopilot.exe", X), ("SHA256SUMS.txt", S)),
                   ((RUST_ASSET, R),), ((RUST_ASSET.lower(), R),), ((RUST_ASSET + ".zip", R),),
                   (("DLSS5-Autopilot-v9.9.9-win64.zip", PZ), (RUST_ASSET, R))):
        for sums in (both + rs_sum, both, rs_sum, f"{'0' * 64}  {RUST_ASSET}\n"):
            for rbody in (pe64, pe64_small, pe32, b"<html>"):
                yield from fetch_req({API: rel(*assets), PZ: _ok(hx=onefile.hex()), R: _ok(hx=rbody.hex()),
                                      X: _ok(hx=pe64.hex()), S: _ok(sums)})
    # selfupdate-hash: a lookalike listed first, another case, a folder
    for sums in (f"{'0' * 64}  old-{RUST_ASSET}\n{sha(pe64)}  {RUST_ASSET}\n",
                 f"{sha(pe64)}  {RUST_ASSET.upper()}\n", f"{sha(pe64)}  *dist/{RUST_ASSET}\n",
                 f"{'0' * 64}  {RUST_ASSET}.old\n{sha(pe64)}  {RUST_ASSET}\n",
                 f"{sha(pe64)}  x{RUST_ASSET}\n"):
        yield from fetch_req({API: rel((RUST_ASSET, R), ("SHA256SUMS.txt", S)), R: _ok(hx=pe64.hex()),
                              S: _ok(sums)})
    # the cached zip of an earlier attempt (#140)
    yield from fetch_req({API: rel(("dlss5-autopilot.zip", Z)), Z: _ok(hx=small.hex())},
                    [t("cache/update-9.9.9.zip", onefile)])
    yield from fetch_req({API: rel(("dlss5-autopilot.zip", Z)), Z: _ok(hx=onefile.hex())},
                    [t("cache/update-9.9.9.zip", b"not a zip")])
    # the release JSON's shapes
    shapes = [{"tag_name": "v1"}, {"tag_name": "v1", "assets": None}, {"tag_name": "v1", "assets": "abc"},
              {"tag_name": "v1", "assets": ""}, {"tag_name": "v1", "assets": 5}, {"tag_name": "v1", "assets": {"a": 1}},
              {"tag_name": "v1", "assets": [{"browser_download_url": Z}]},
              {"tag_name": "v1", "assets": [{"name": 5, "browser_download_url": Z}]},
              {"tag_name": "v1", "assets": [{"name": "a.zip", "browser_download_url": Z}, {"name": 5}]},
              {"tag_name": "v1", "assets": [{"name": "a.exe", "browser_download_url": X}, {"name": 5}]},
              {"tag_name": "v1", "assets": [{"name": "a.zip"}]},
              {"tag_name": "v1", "assets": [{"name": "a.zip", "browser_download_url": None},
                                            {"name": "b.exe", "browser_download_url": X}]},
              {"tag_name": "v1", "assets": [{"name": "SHA256SUMS.txt"}]},
              {"tag_name": "v1", "assets": [None]}, {"tag_name": "v1", "assets": [[1]]},
              {"tag_name": 5, "assets": []}, {"tag_name": None, "assets": [{"name": "a.zip", "browser_download_url": Z}]},
              {"tag_name": "vVv2", "assets": [{"name": "a.zip", "browser_download_url": Z}]},
              {"tag_name": "", "assets": [{"name": "a.ZIP", "browser_download_url": Z}]},
              {"tag_name": "v1", "assets": [{"name": "a.zip", "browser_download_url": 5}]},
              [1], "x", {}]
    for sh in shapes:
        yield from fetch_req({API: rnet._ok(json.dumps(sh)), Z: _ok(hx=onefile.hex()), X: _ok(hx=pe64_small.hex())})
    for exc in (E("HTTPError", "Not Found", code=404), E("HTTPError", "rate limit", code=403)):
        yield from fetch_req({API: _x(exc)})
    yield from fetch_req({API: rel(("dlss5-autopilot.zip", Z)), Z: _ok(hx=onefile.hex())},
                    [{"path": f"tmp/{selfupdate.PREFIX}stale999", "dir": True},
                     {"path": f"tmp/{selfupdate.PREFIX}stale999", "dir": True, "dage": 3 * 86400}])

    # ---- settle (#450)
    app = "app/dlss5-autopilot.exe"
    for settled in (None, "2.1.1", "9.9", 5):
        for version in ("", "9.9"):
            for extra in ([], [t("app/dlss5-autopilot.old.exe", b"MZ")],
                          [t("app/dlss5-autopilot.old.exe", b"MZ", ro=True), t("app/_internal.old/a.dll", b"a")],
                          [t("app/_internal.old/a.dll", b"a"), t("app/_internal.old/sub/b.dll", b"b")],
                          [t("app/_internal.old/a.dll", b"a"), t("app/_internal.old/sub/b.dll", b"b", ro=True),
                           t("app/_internal.old/z.dll", b"z")],
                          [{"path": "app/dlss5-autopilot.old.exe", "dir": True}, t("app/_internal.old/a.dll", b"a")]):
                setup = [t(app, b"MZ")] + extra
                if settled is not None:
                    setup.append(t("settings.json", json.dumps({"update_settled": settled})))
                dd = d()
                yield {"op": "settle", "dir": dd, "exe": str(Path(dd) / app), "version": version, "setup": setup}
    yield {"op": "settle", "dir": d(), "setup": [t("app/dlss5-autopilot.old.exe", b"MZ")]}

    # ---- what apply_and_restart would start
    st = f"tmp/{selfupdate.PREFIX}abcdefgh/dlss5-autopilot.exe"
    for exe in (True, False):
        for staged, internal in ((True, False), (True, True), (False, False)):
            dd = d()
            setup = [{"path": "tmp", "dir": True}, t(app, b"MZ")]
            if staged:
                setup.append(t(st, b"MZ"))
            if internal:
                setup.append(t(f"tmp/{selfupdate.PREFIX}abcdefgh/_internal/x.dll", b"x"))
            r = {"op": "prepare_restart", "dir": dd, "tmp": str(Path(dd) / "tmp"), "new_exe": str(Path(dd) / st),
                 "setup": setup}
            if exe:
                r["exe"] = str(Path(dd) / app)
            yield r


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
# selfupdate-hash: fetch_rs looks a hash up by the listed file's own name,
# exactly (ignoring case), not by endswith. selfupdate-bat: the swap script
# goes out with one CRLF per line. fetch() (core/'s) is unchanged.
import contextlib  # noqa: E402
import pathlib  # noqa: E402


def _exact(sums, name):
    want = name.lower()
    for line in sums.splitlines():
        parts = line.strip().split()
        if len(parts) >= 2:
            listed = parts[1].lstrip("*").replace(chr(92), "/")
            if listed.rsplit("/", 1)[-1].lower() == want:
                return parts[0].lower()
    return None


@contextlib.contextmanager
def _twin(op):
    old_eh, old_wt = selfupdate._expected_hash, pathlib.Path.write_text

    def wt(self, data, encoding=None, errors=None, newline=None):
        if self.name == "dlss5-autopilot-update.bat":
            return self.write_bytes(data.replace("\r\n", "\n").replace("\n", "\r\n").encode(encoding or "utf8"))
        return old_wt(self, data, encoding=encoding, errors=errors, newline=newline)
    if op == "fetch_rs":
        selfupdate._expected_hash = _exact
    pathlib.Path.write_text = wt
    try:
        yield
    finally:
        selfupdate._expected_hash, pathlib.Path.write_text = old_eh, old_wt


def py_fixed(req):
    op = req.get("op")
    if op not in ("fetch_rs", "prepare_restart"):
        return None
    with _twin(op):
        ans = py_answer(req)
    return {"id": "selfupdate-hash" if op == "fetch_rs" else "selfupdate-bat", "ans": ans}
