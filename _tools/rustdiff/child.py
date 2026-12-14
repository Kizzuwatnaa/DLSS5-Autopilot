r"""core/child.py against the port: real, harmless programs (cmd, findstr,
ping) started through child.run / child.popen on both sides, and what they
saw - exit codes, output, stdin, the working folder, the argument quoting
(list2cmdline), the environment with the bootloader's _PYI_* variables
dropped (#136), timeouts, check=True, a missing program or folder, text mode
in the ANSI code page and in UTF-8.

Running from source there is no DLL directory to lift on the Python side,
and the Rust build never has one, so the lift itself is not asked about.
"""
from __future__ import annotations

import os
import subprocess
from pathlib import Path

from core import child

_IO = {"pipe": subprocess.PIPE, "null": subprocess.DEVNULL, "stdout": subprocess.STDOUT}


def py_answer(req: dict):
    kw = {}
    for k in ("cwd", "env", "creationflags", "text", "encoding", "errors"):
        if req.get(k) is not None:
            kw[k] = req[k]
    for k in ("stdin", "stdout", "stderr"):
        if req.get(k):
            kw[k] = _IO[req[k]]
    setenv = req.get("setenv") or {}
    for k, v in setenv.items():
        os.environ[k] = v

    def show(b):
        if b is None:
            return None
        return b if isinstance(b, str) else b.hex()
    try:
        if req["op"] == "run":
            inp = bytes.fromhex(req["input"]) if req.get("input") is not None else None
            if inp is not None and req.get("text"):
                inp = inp.decode("ascii")
            r = child.run(req["args"], input=inp, capture_output=req.get("capture", False),
                          timeout=req.get("timeout"), check=req.get("check", False), **kw)
            return {"ok": {"returncode": r.returncode, "stdout": show(r.stdout), "stderr": show(r.stderr)}}
        p = child.popen(req["args"], **kw)
        out, _ = p.communicate()
        return {"ok": {"returncode": p.returncode, "stdout": show(out if out is not None else (b"" if not req.get("text") else ""))}}
    except Exception as e:
        return {"err": type(e).__name__, "msg": str(e)}
    finally:
        for k in setenv:
            os.environ.pop(k, None)


def requests(base: Path, games: list[Path]):
    base.mkdir(parents=True, exist_ok=True)
    raw = base / "bytes.bin"
    raw.write_bytes(bytes(range(0x20, 0x7f)) + b"\r\n" + bytes(range(0x80, 0x100)) + b"\r\nend\rx\n")
    ascii_ = base / "ascii.txt"
    ascii_.write_bytes(b"line1\r\nline2\rline3\nline4")
    utf = base / "utf8.txt"
    utf.write_bytes("caf\u00e9 \u015f\u0131k \u65e5\r\n".encode("utf-8"))
    cmd = ["cmd", "/c"]
    pyi = {"_PYI_APPLICATION_HOME_DIR": "C:\\x", "_pyi_lower": "y", "_PYI_PARENT_PROCESS_LEVEL": "1",
           "KEEP_ME_dlss5": "kept"}
    R = []
    for cap in (True, False):
        for chk in (False, True):
            R.append({"args": cmd + ["exit 3"], "capture": cap, "check": chk, "stdout": None if cap else "null"})
            R.append({"args": cmd + ["exit 0"], "capture": cap, "check": chk, "stdout": None if cap else "null"})
    R.append({"args": cmd + ["exit -1"], "capture": True})
    R.append({"args": cmd + ["exit 3221225477"], "capture": True, "check": True})
    for txt in (None, True):
        R.append({"args": cmd + ["echo hello"], "capture": True, "text": txt})
        R.append({"args": cmd + ["echo", 'a "b" c', "d\\\\", "", "tab\there", 'x\\"y', "e\\ f\\"], "capture": True, "text": txt})
        R.append({"args": cmd + ["echo err 1>&2"], "capture": True, "text": txt})
        R.append({"args": cmd + ["echo out& echo err 1>&2& echo out2"], "stdout": "pipe", "stderr": "stdout", "text": txt})
        R.append({"args": cmd + ["type", str(raw)], "capture": True, "text": txt})
        R.append({"args": cmd + ["type", str(ascii_)], "capture": True, "text": txt})
    for enc, err in (("utf8", "replace"), ("utf8", None), ("utf-8", "replace")):
        for f in (raw, ascii_, utf):
            R.append({"args": cmd + ["type", str(f)], "capture": True, "text": True, "encoding": enc, "errors": err})
    for se in ({}, pyi):
        R.append({"args": cmd + ["set"], "capture": True, "text": True, "setenv": se})
        R.append({"args": cmd + ["echo [%_PYI_APPLICATION_HOME_DIR%] [%PYINSTALLER_RESET_ENVIRONMENT%] [%KEEP_ME_dlss5%]"],
                  "capture": True, "setenv": se})
    sysroot = os.environ.get("SYSTEMROOT", r"C:\Windows")
    R.append({"args": cmd + ["set"], "capture": True, "text": True,
              "env": {"SYSTEMROOT": sysroot, "COMSPEC": os.environ.get("COMSPEC", ""), "A_VAR": "1", "_PYI_KEPT_WHEN_GIVEN": "x"}})
    R.append({"args": cmd + ["set"], "capture": True, "text": True, "env": {"COMSPEC": os.environ.get("COMSPEC", "")}})
    R.append({"args": ["findstr", "x"], "capture": True, "input": b"ax\r\nb\r\nx2\r\n".hex()})
    R.append({"args": ["findstr", "x"], "capture": True, "input": b"ax\nb\nx2\n".hex(), "text": True})
    R.append({"args": ["findstr", "x"], "capture": True, "input": ""})
    R.append({"args": ["findstr", "zzz"], "capture": True, "input": (b"a" * 300000 + b"\r\n").hex(), "check": True})
    R.append({"args": cmd + ["cd"], "capture": True, "cwd": str(base)})
    R.append({"args": cmd + ["cd"], "capture": True, "cwd": str(base / "missing")})
    R.append({"args": ["no-such-program-dlss5.exe", "x"], "capture": True})
    R.append({"args": [str(base / "missing.exe")], "capture": True})
    R.append({"args": [str(raw)], "capture": True})
    R.append({"args": ["ping", "-n", "4", "127.0.0.1"], "capture": True, "timeout": 0.4})
    R.append({"args": ["ping", "-n", "4", "127.0.0.1"], "capture": True, "timeout": 0.4, "text": True})
    R.append({"args": cmd + ["exit 2"], "capture": True, "timeout": 30, "check": True})
    R.append({"args": cmd + ["echo hidden"], "capture": True, "creationflags": 0x08000000})
    R.append({"args": cmd + ["echo hidden"], "capture": True, "creationflags": 0x08000000 | 0x00000200})
    for r in R:
        yield {"op": "run", **r}
    for r in ({"args": cmd + ["echo out& echo err 1>&2"], "stdout": "pipe", "stderr": "stdout"},
              {"args": cmd + ["echo out& echo err 1>&2"], "stdout": "pipe", "stderr": "null"},
              {"args": cmd + ["echo x"], "stdout": "null"},
              {"args": cmd + ["exit 7"], "stdout": "pipe", "creationflags": 0x08000000},
              {"args": cmd + ["type", str(raw)], "stdout": "pipe", "text": True},
              {"args": cmd + ["set"], "stdout": "pipe", "text": True, "setenv": pyi},
              {"args": ["no-such-program-dlss5.exe"], "stdout": "pipe"}):
        yield {"op": "popen", **r}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
# child-decode: text-mode output the decoder refuses is decoded with
# errors="replace" (core/ gave None with two pipes, raised with one). The
# twin is core/ itself asked with errors="replace".
def py_fixed(req):
    if not req.get("text") or req.get("errors") == "replace":
        return None
    return {"id": "child-decode", "ans": py_answer(dict(req, errors="replace"))}


def FIXED(base):
    raw = str(base / "bytes.bin")
    two = {"op": "run", "args": ["cmd", "/c", "type", raw], "capture": True, "text": True,
           "stdout": None}
    one = {"op": "run", "args": ["cmd", "/c", "type", raw], "stdout": "pipe", "text": True}
    out = []
    for req, py in ((two, None), (one, None)):
        py = py_answer(req)
        rs = py_answer(dict(req, errors="replace"))
        out.append({"id": "child-decode", "req": req, "py": py, "rs": rs})
    # the bug, stated: None with two pipes, UnicodeDecodeError with one
    assert out[0]["py"]["ok"]["stdout"] is None, out[0]["py"]
    assert out[1]["py"]["err"] == "UnicodeDecodeError", out[1]["py"]
    return out
