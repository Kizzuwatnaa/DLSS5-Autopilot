r"""Shared pieces of the Python-vs-Rust diff: the probe process, a minimal PE
writer for fixtures, and the game folders on this machine.

Each module of the port has _tools/rustdiff/<module>.py with two functions:

    requests(base: Path, games: list[Path]) -> iterable of request dicts
        base is an empty scratch folder for fixtures; games is every game
        folder on this machine (empty with --fixtures)
    py_answer(req: dict) -> {"ok": value} or {"err": "<exception class>"}

and the port has rust/target/release/probe-<module>.exe answering the same
requests. _tools/rust_diff.py runs them.
"""
from __future__ import annotations

import json
import os
import struct
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
# DLSS5_RUSTDIFF_RELEASE: the probes of another target folder (a second
# build diffed while the first one's probes are still in use)
RELEASE = Path(os.environ.get("DLSS5_RUSTDIFF_RELEASE") or ROOT / "rust" / "target" / "release")


def probe_exe(module: str) -> Path:
    return RELEASE / f"probe-{module}.exe"


_LOG_DIR: Path | None = None


def log_dir() -> Path:
    """A scratch folder for both sides' autopilot.log during a diff, so a
    question (pe's "stopped looking" warning on a big folder) never writes
    into the person's real %LOCALAPPDATA% log. The probes get it as
    DLSS5_LOG_DIR (core/src/log.rs); core.log's DIR/FILE point into it."""
    global _LOG_DIR
    if _LOG_DIR is None:
        import tempfile
        # A worker process (backend's one-question Python side) inherits the
        # parent's folder: the probe got that one, and a fresh mkdtemp per
        # question made every log-relative answer differ (mirror.default_dir).
        env = os.environ.get("DLSS5_LOG_DIR", "")
        if "dlss5-rustdiff-log-" in env and Path(env).is_dir():
            _LOG_DIR = Path(env)
        else:
            _LOG_DIR = Path(tempfile.mkdtemp(prefix="dlss5-rustdiff-log-"))
        from core import log
        log.DIR = _LOG_DIR
        log.FILE = _LOG_DIR / "autopilot.log"
        # in this process too, so os.environ is the same on both sides
        # (selfupdate's and child's questions compare the environment)
        os.environ["DLSS5_LOG_DIR"] = str(_LOG_DIR)
    return _LOG_DIR


class Probe:
    def __init__(self, module: str):
        log_dir()
        env = dict(os.environ)
        self.p = subprocess.Popen([str(probe_exe(module))], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, text=True,
                                  encoding="utf-8", bufsize=1, env=env)

    def ask(self, req: dict):
        self.p.stdin.write(json.dumps(req) + "\n")
        self.p.stdin.flush()
        line = self.p.stdout.readline()
        if not line:
            raise RuntimeError(f"probe died on {req}")
        return json.loads(line)

    def close(self):
        try:
            self.p.stdin.close()
            self.p.wait(timeout=10)
        except Exception:
            self.p.kill()


def _forms(base: Path) -> list[tuple[str, str]]:
    """(spelling, token) for this run's scratch folders: JSON-escaped
    (inside a string that holds JSON), forward-slash and plain."""
    out = []
    for tok, d in (("{base}", base), ("{logs}", log_dir())):
        s = str(d)
        out += [(s.replace("\\", "\\\\"), tok + "<esc>"), (s.replace("\\", "/"), tok + "<fwd>"), (s, tok)]
    return out


def _walk(v, fn):
    if isinstance(v, str):
        return fn(v)
    if isinstance(v, list):
        return [_walk(x, fn) for x in v]
    if isinstance(v, dict):
        return {_walk(k, fn): _walk(x, fn) for k, x in v.items()}
    return v


def unbase(v, base: Path):
    """`v` with this run's scratch folders written as tokens."""
    forms = _forms(base)

    def fn(s):
        for form, tok in forms:
            s = s.replace(form, tok)
        return s
    return _walk(v, fn)


def rebase(v, base: Path):
    """unbase() undone for this run."""
    forms = _forms(base)

    def fn(x):
        for form, tok in forms:
            x = x.replace(tok, form) if tok.endswith(">") else x
        for form, tok in forms:
            x = x.replace(tok, form) if not tok.endswith(">") else x
        return x
    return _walk(v, fn)


def load_fixed(module: str, base: Path) -> list:
    """The recorded proofs in _tools/rustdiff/fixed/<module>.json: each a
    question whose core/ answer (the bug) and port answer (the fix) were
    read by hand and labelled with the finding."""
    p = Path(__file__).parent / "fixed" / f"{module}.json"
    if not p.is_file():
        return []
    from core import update  # the answers were recorded on 3.0.0
    rows = json.loads(p.read_text(encoding="utf-8")
                      .replace('"tool": "3.0.0"', f'"tool": "{update.VERSION}"'))
    bad = [r for r in rows if r.get("id") in (None, "", "?")]
    if bad:
        raise ValueError(f"{p}: {len(bad)} proofs not labelled with a finding")
    return rebase(rows, base)


def same(a, b) -> bool:
    """JSON-equal: tuples are lists, and ints equal to floats stay apart."""
    return json.dumps(a, sort_keys=True) == json.dumps(b, sort_keys=True)


def game_dirs() -> list[Path]:
    from core import games
    out = []
    for g in games.scan_all():
        try:
            d = Path(g.install_dir)
        except Exception:
            continue
        if d.is_dir():
            out.append(d)
    return list(dict.fromkeys(out))


def touch(path: Path, data: bytes | str = b"") -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    if isinstance(data, str):
        data = data.encode("utf-8")
    path.write_bytes(data)
    return path


def _version_blob(base_rva, v):
    """A resource tree (RT_VERSION/1/0x409) and a VS_VERSION_INFO saying
    `v` (up to four numbers), laid out from `base_rva`."""
    a, b, c, d = (list(v) + [0, 0, 0, 0])[:4]
    head = struct.pack("<HHH", 92, 52, 0) + "VS_VERSION_INFO\0".encode("utf-16-le")
    head += b"\0" * (-len(head) % 4)
    ffi = struct.pack("<13I", 0xFEEF04BD, 0x10000, (a << 16) | b, (c << 16) | d, (a << 16) | b, (c << 16) | d,
                      0x3F, 0, 0x40004, 2, 0, 0, 0)
    t = struct.pack("<IIHHHH", 0, 0, 0, 0, 0, 1) + struct.pack("<II", 16, 0x80000000 | 24)
    t += struct.pack("<IIHHHH", 0, 0, 0, 0, 0, 1) + struct.pack("<II", 1, 0x80000000 | 48)
    t += struct.pack("<IIHHHH", 0, 0, 0, 0, 0, 1) + struct.pack("<II", 0x409, 72)
    t += struct.pack("<IIII", base_rva + 88, 92, 0, 0)
    return t + head + ffi


def make_pe(path: Path, bits: int = 64, imports=(), delay=(), exports=None,
            blob: bytes = b"", pad: int = 0, delay_va: bool = False, version=None) -> Path:
    """A minimal valid PE: one section holding imports, delay imports,
    exports (name -> int or str), a version resource when `version` is a
    tuple (what pe.file_version and Windows' version API read) and any
    extra bytes."""
    path.parent.mkdir(parents=True, exist_ok=True)
    va0, raw0 = 0x1000, 0x400
    sec = bytearray()

    def put(data: bytes) -> int:
        while len(sec) % 8:
            sec.append(0)
        off = len(sec)
        sec.extend(data)
        return va0 + off

    def cstr(s: str) -> int:
        return put(s.encode("ascii") + b"\0")

    thunk = put(b"\0" * 16)
    imp_rva = 0
    if imports:
        names = [cstr(n) for n in imports]
        desc = b"".join(struct.pack("<IIIII", 0, 0, 0, n, thunk) for n in names)
        imp_rva = put(desc + b"\0" * 20)
    dly_rva = 0
    if delay:
        names = [cstr(n) for n in delay]
        attrs = 0 if delay_va else 1
        desc = b"".join(struct.pack("<IIIIIIII", attrs, n, 0, thunk, 0, 0, 0, 0)
                        for n in names)
        dly_rva = put(desc + b"\0" * 32)
    exp_rva = exp_size = 0
    if exports:
        items = sorted(exports.items())
        data_rvas = []
        for _name, val in items:
            if isinstance(val, int):
                data_rvas.append(put(struct.pack("<I", val)))
            else:
                data_rvas.append(cstr(val))
        name_rvas = [cstr(n) for n, _ in items]
        funcs = put(b"".join(struct.pack("<I", r) for r in data_rvas))
        nptr = put(b"".join(struct.pack("<I", r) for r in name_rvas))
        ords = put(b"".join(struct.pack("<H", i) for i in range(len(items))))
        exp_rva = put(struct.pack("<IIHHIIIIIII", 0, 0, 0, 0, 0, 1, len(items),
                                  len(items), funcs, nptr, ords))
        exp_size = 40
    res_rva = res_size = 0
    if version is not None:
        at = va0 + len(sec) + (-len(sec) % 8)
        res = _version_blob(at, version)
        res_rva, res_size = put(res), len(res)
        assert res_rva == at
    if blob:
        put(blob)
    while len(sec) % 0x200:
        sec.append(0)

    plus = bits == 64
    opt_size = 240 if plus else 224
    dirs = [(0, 0)] * 16
    dirs[0] = (exp_rva, exp_size)
    dirs[1] = (imp_rva, 20 * (len(imports) + 1) if imports else 0)
    dirs[2] = (res_rva, res_size)
    dirs[13] = (dly_rva, 32 * (len(delay) + 1) if delay else 0)
    if plus:
        opt = struct.pack("<HBBIIIIIQIIHHHHHHIIIIHHQQQQII", 0x20B, 14, 0, len(sec), 0, 0,
                          0, va0, 0x140000000, 0x1000, 0x200, 6, 0, 0, 0, 6, 0, 0,
                          va0 + len(sec), raw0, 0, 3, 0x8160, 0x100000, 0x1000,
                          0x100000, 0x1000, 0, 16)
    else:
        opt = struct.pack("<HBBIIIIIIIIIHHHHHHIIIIHHIIIIII", 0x10B, 14, 0, len(sec), 0, 0,
                          0, va0, va0, 0x400000, 0x1000, 0x200, 6, 0, 0, 0, 6, 0, 0,
                          va0 + len(sec), raw0, 0, 3, 0x8140, 0x100000, 0x1000,
                          0x100000, 0x1000, 0, 16)
    opt += b"".join(struct.pack("<II", a, b) for a, b in dirs)
    assert len(opt) == opt_size, (len(opt), opt_size)
    coff = struct.pack("<HHIIIHH", 0x8664 if plus else 0x14C, 1, 0, 0, 0,
                       opt_size, 0x22)
    shdr = struct.pack("<8sIIIIIIHHI", b".rdata", len(sec), va0, len(sec), raw0,
                       0, 0, 0, 0, 0x40000040)
    dos = bytearray(0x40)
    dos[:2] = b"MZ"
    dos[2:4] = b"\x90\x00"
    struct.pack_into("<I", dos, 0x3C, 0x40)
    head = bytes(dos) + b"PE\0\0" + coff + opt + shdr
    head += b"\0" * (raw0 - len(head))
    path.write_bytes(head + bytes(sec) + b"\0" * pad)
    return path
