r"""core/dxvk.py against the port: which DLLs go where for D3D8/9/10/11 and
32/64-bit (the Source engine's bin\ and bin\win64\, #224), the release
asset picked out of recorded and hand-made GitHub answers, the .tar.gz
reader (tarfile + gzip semantics: GNU long names, pax, ustar prefixes, v7
directories, old GNU sparse members, cut downloads at every depth, bad
CRCs, trailing garbage, corrupt deflate data, bad header fields), the
DXVK-or-not test that guards the backup, and whole installs on the fake
network with backups, an unreadable existing file and archives that lack
a member.

The network is the fake in rustdiff/net.py; the cache and the game folder
live in each request's own scratch folder. This machine's game folders are
only read (target_dir, is_dxvk, wanted, logs_for).
"""
from __future__ import annotations

import gzip
import io
import json
import os
import random
import struct
import subprocess
import tarfile
import zlib
from pathlib import Path

from core import dxvk, pe

from . import make_pe
from .net import E, _ok, _x, err, run

API = dxvk.API
URL = "https://github.com/doitsujin/dxvk/releases/download/v2.9/dxvk-2.9.tar.gz"
REAL_CACHE = Path(os.environ.get("LOCALAPPDATA", "")) / "dlss5-autopilot"
RECORDED_API = REAL_CACHE / "api-cache" / "773377f6de7abffd2c700b2d63b2f58f.json"
MB = 1 << 20


# ----------------------------------------------------------------- answers

def _norm(out: dict) -> dict:
    # zlib's own wording is not miniz's; the class and the first words are
    if out.get("err") == "ReadError" and str(out.get("msg", "")).startswith("zlib error"):
        out["msg"] = "zlib error"
    return out


def _icacls(paths, args):
    for p in paths:
        subprocess.run(["icacls", str(p), *args], capture_output=True)


def py_answer(req: dict):
    op = req["op"]
    try:
        if op == "consts":
            return {"ok": {
                "API": dxvk.API,
                "FILES_BY_API": [[a, list(f)] for a, f in dxvk.FILES_BY_API.items()],
                "FILES": list(dxvk.FILES), "ALL_FILES": list(dxvk.ALL_FILES),
                "NEEDS_DXVK": [[a, f] for a, f in dxvk.NEEDS_DXVK.items()],
                "APIS": list(dxvk.APIS), "SOURCE_RENDERER": dxvk.SOURCE_RENDERER,
                "TARGET_DIRS": list(dxvk.TARGET_DIRS), "BACKUP_SUFFIX": dxvk.BACKUP_SUFFIX}}
        if op == "files_for":
            return {"ok": list(dxvk.files_for(req["api"]))}
        if op == "target_dir":
            return {"ok": dxvk.target_dir(Path(req["dir"]), req["x64"], req["api"])}
        if op == "wanted":
            return {"ok": dxvk.wanted(Path(req["exe"]) if req["exe"] is not None else None)}
        if op == "logs_for":
            return {"ok": list(dxvk.logs_for(Path(req["exe"]) if req["exe"] is not None else None))}
        if op == "is_dxvk":
            return {"ok": dxvk.is_dxvk(Path(req["path"]))}
    except Exception as e:
        return {"err": type(e).__name__}
    log: list[str] = []

    def go():
        d = Path(req["dir"])
        deny = [d / r for r in req.get("deny", [])]
        _icacls(deny, ["/deny", "*S-1-1-0:(RD)"])
        try:
            if op == "extract":
                dxvk._extract(d / req["tgz"], req["suffix"], d / req["dest"])
                return None
            if op == "resolve":
                return list(dxvk.resolve())
            if op == "install":
                v, w = dxvk.install(d / req["game"], req["x64"], log.append, api=req["api"])
                return [v, w]
        finally:
            _icacls(deny, ["/reset"])
        raise AssertionError(op)

    out = _norm(run(req, go))
    out["log"] = log
    return out


# ----------------------------------------------------------------- archives

def _rand(n: int, seed: int) -> bytes:
    return random.Random(seed).randbytes(n)


def _tar(members, fmt=tarfile.GNU_FORMAT) -> bytes:
    """members: (name, data | None for a dir, type)"""
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w", format=fmt) as t:
        for name, data, typ in members:
            ti = tarfile.TarInfo(name)
            ti.mtime = 1700000000
            if typ == "dir":
                ti.type = tarfile.DIRTYPE
                t.addfile(ti)
            elif typ in ("sym", "lnk"):
                ti.type = tarfile.SYMTYPE if typ == "sym" else tarfile.LNKTYPE
                ti.linkname = data
                t.addfile(ti)
            else:
                ti.size = len(data)
                if typ != "file":
                    ti.type = typ
                t.addfile(ti, io.BytesIO(data))
    return buf.getvalue()


def _gz(raw: bytes, **kw) -> bytes:
    return gzip.compress(raw, mtime=0, **kw)


def _hdr(name=b"f", size=0, typ=b"0", prefix=b"", raw_size=None, magic=b"ustar\x0000",
         linkname=b"", extra=None, mtime=None, signed=False) -> bytes:
    """One hand-made 512-byte header; raw_size writes the size field as is."""
    h = bytearray(512)
    h[0:len(name)] = name[:100]
    h[100:108] = b"0000644\0"
    h[108:116] = b"0000000\0"
    h[116:124] = b"0000000\0"
    h[124:136] = raw_size if raw_size is not None else b"%011o\0" % size
    h[136:148] = mtime if mtime is not None else b"14000000000\0"
    h[156:157] = typ
    h[157:157 + len(linkname)] = linkname
    h[257:265] = magic
    h[345:345 + len(prefix)] = prefix
    if extra:
        for off, b in extra.items():
            h[off:off + len(b)] = b
    h[148:156] = b"        "
    s = sum(struct.unpack("512b", bytes(h))) if signed else sum(h)
    h[148:156] = b"%06o\0 " % (s & 0o777777)
    return bytes(h)


def _data(b: bytes) -> bytes:
    return b + b"\0" * (-len(b) % 512)


END = b"\0" * 1024


def _sparse_hdr(name, realsize, structs, ext=False, size=None):
    extra = {}
    pos = 386
    for off, num in structs:
        extra[pos] = b"%011o\0" % off
        extra[pos + 12] = b"%011o\0" % num
        pos += 24
    extra[482] = b"\1" if ext else b"\0"
    extra[483] = b"%011o\0" % realsize
    total = sum(n for _, n in structs) if size is None else size
    return _hdr(name, size=total, typ=b"S", magic=b"ustar  \0", extra=extra)


def archives() -> dict[str, bytes]:
    """name -> .tar.gz bytes"""
    A: dict[str, bytes] = {}
    small = {f"{a}/{n}": (f"{a}:{n}:".encode() + b"DXVK" * 50) for a in ("x32", "x64")
             for n in ("d3d9.dll", "d3d11.dll", "d3d8.dll", "dxgi.dll", "d3d10core.dll")}
    base = [("dxvk-2.9", None, "dir")]
    for a in ("x32", "x64"):
        base.append((f"dxvk-2.9/{a}", None, "dir"))
        base += [(f"dxvk-2.9/{k}", v, "file") for k, v in small.items() if k.startswith(a)]
    A["good"] = _gz(_tar(base))
    A["good_ustar"] = _gz(_tar(base, tarfile.USTAR_FORMAT))
    A["good_pax"] = _gz(_tar(base, tarfile.PAX_FORMAT))
    A["gnu_l9"] = gzip.compress(_tar(base), compresslevel=1, mtime=5)
    long_dir = "dxvk-2.9/" + "very-long-folder-name/" * 6
    longs = [(long_dir + k, v, "file") for k, v in small.items()]
    A["long_gnu"] = _gz(_tar(longs))
    A["long_pax"] = _gz(_tar(longs, tarfile.PAX_FORMAT))
    pre = "p/" + "q" * 90 + "/"
    A["long_ustar"] = _gz(_tar([(pre + k, v, "file") for k, v in small.items()], tarfile.USTAR_FORMAT))
    A["unicode"] = _gz(_tar([("dxvk-\u00e7/x64/d3d11.dll", b"u" * 9, "file"),
                             ("dxvk-\u00e7/X64/DXGI.DLL", b"U" * 9, "file")], tarfile.PAX_FORMAT))
    A["dir_named"] = _gz(_tar([("a/x64/d3d11.dll", None, "dir"), ("b/x64/d3d11.dll", b"real", "file")]))
    A["sym_only"] = _gz(_tar([("a/x64/d3d11.dll", "target", "sym"), ("a/x64/dxgi.dll", "t", "lnk")]))
    A["sym_then_file"] = _gz(_tar([("a/x64/d3d11.dll", "target", "sym"), ("b/x64/d3d11.dll", b"f", "file")]))
    A["contig"] = _gz(_tar([("a/x64/d3d11.dll", b"seven", tarfile.CONTTYPE)]))
    A["unknown_type"] = _gz(_tar([("a/x64/zz", b"Z" * 700, b"Z"), ("a/x64/d3d11.dll", b"after", "file")]))
    A["fifo"] = _gz(_tar([("a/x64/d3d11.dll", b"", tarfile.FIFOTYPE), ("b/x64/d3d11.dll", b"x", "file")]))
    A["empty_member"] = _gz(_tar([("a/x64/d3d11.dll", b"", "file")]))
    A["x64only"] = _gz(_tar([("d/x64/d3d11.dll", b"a", "file"), ("d/x64/dxgi.dll", b"b", "file")]))
    A["no_dxgi"] = _gz(_tar([("d/x64/d3d11.dll", b"a", "file"), ("d/x32/d3d11.dll", b"b", "file")]))
    # bigger members: data that does not compress, so a cut lands in it
    big = [("d", None, "dir"), ("d/x64/dxgi.dll", _rand(300_000, 1), "file"),
           ("d/x64/d3d11.dll", _rand(2 * MB + 123, 2), "file"),
           ("d/x32/d3d9.dll", _rand(70_000, 3), "file")]
    good_big = _gz(_tar(big), compresslevel=1)
    A["big"] = good_big
    for frac in (0.02, 0.1, 0.13, 0.3, 0.5, 0.6, 0.9, 0.99):
        A[f"big_cut{int(frac * 100)}"] = good_big[:int(len(good_big) * frac)]
    for k in (1, 4, 8, 9, 12, 20):
        A[f"big_minus{k}"] = good_big[:-k]
    A["big_badcrc"] = good_big[:-8] + bytes([good_big[-8] ^ 1]) + good_big[-7:]
    A["big_badlen"] = good_big[:-4] + struct.pack("<I", 7)
    # the first member's trailer, cut anywhere and at a block boundary
    raw_big = _tar(big)
    A["two_members"] = _gz(raw_big[:5120]) + _gz(raw_big[5120:])
    A["zeros_after"] = good_big + b"\0" * 100
    A["junk_after"] = good_big + b"JUNK"
    A["one_byte_after"] = good_big + b"\x1f"
    A["gz_after_short"] = _gz(raw_big[:2048]) + b"\x1f\x8b\x08"
    # small archive whose first member is cut
    g = A["good"]
    for cut in (0, 1, 2, 5, 10, 11, 15, 30, 60, len(g) - 30, len(g) - 9, len(g) - 1):
        A[f"good_cut{cut}"] = g[:cut]
    # gzip header flags
    raw = _tar(base)
    co = zlib.compressobj(9, zlib.DEFLATED, -15)
    body = co.compress(raw) + co.flush()
    tail = struct.pack("<II", zlib.crc32(raw), len(raw))
    A["flags_all"] = (b"\x1f\x8b\x08\x1e" + b"\0" * 6 + b"\x03\x00abc" + b"name.tar\0"
                      + b"comment\0" + b"\xaa\xbb" + body + tail)
    A["flags_name_eof"] = b"\x1f\x8b\x08\x08" + b"\0" * 6 + b"noend"
    A["flags_extra_short"] = b"\x1f\x8b\x08\x04" + b"\0" * 6 + b"\x10\x00ab"
    A["flags_hcrc_short"] = b"\x1f\x8b\x08\x02" + b"\0" * 6 + b"\xaa"
    A["method7"] = b"\x1f\x8b\x07\x00" + b"\0" * 6 + body + tail
    A["corrupt_start"] = b"\x1f\x8b\x08\x00" + b"\0" * 6 + b"\xff\xff\xff\xff" + body + tail
    A["not_gzip_tar"] = raw
    A["not_gzip_text"] = b"<html>blocked</html>"
    A["empty"] = b""
    A["gz_empty"] = _gz(b"")
    A["gz_short"] = _gz(b"x" * 100)
    A["gz_garbage"] = _gz(b"g" * 512)
    A["gz_zeros"] = _gz(b"\0" * 2048)
    # hand-made headers
    f1 = _data(b"one")
    A["bad_size_first"] = _gz(_hdr(b"a/x64/d3d11.dll", raw_size=b"zz\0         ") + f1 + END)
    A["bad_size_second"] = _gz(_hdr(b"a/x32/d3d9.dll", 3) + f1
                               + _hdr(b"a/x64/d3d11.dll", raw_size=b"9\0          ") + f1 + END)
    A["bad_mtime"] = _gz(_hdr(b"a/x64/d3d11.dll", 3, mtime=b"x" * 12) + f1 + END)
    A["bad_chk_second"] = _gz(_hdr(b"a/x32/d3d9.dll", 3) + f1
                              + bytes(511) + b"\1" + _hdr(b"a/x64/d3d11.dll", 3) + f1 + END)
    A["octal_forms"] = _gz(_hdr(b"a/x64/d3d11.dll", raw_size=b"  0o3_0 \0   ") + _data(b"x" * 24) + END)
    A["octal_plus"] = _gz(_hdr(b"a/x64/d3d11.dll", raw_size=b"+3\0         ") + f1 + END)
    A["octal_underscore_bad"] = _gz(_hdr(b"a/x64/d3d11.dll", raw_size=b"3__0\0       ") + f1 + END)
    A["octal_space_size"] = _gz(_hdr(b"a/x64/d3d11.dll", raw_size=b"           \0") + END)
    A["b256_size"] = _gz(_hdr(b"a/x64/d3d11.dll", raw_size=b"\x80" + b"\0" * 10 + b"\x03") + f1 + END)
    A["b256_negative"] = _gz(_hdr(b"a/x64/d3d11.dll", raw_size=b"\xff" * 12) + f1 + END)
    A["b256_neg_second"] = _gz(_hdr(b"a/x32/d3d9.dll", 3) + f1
                               + _hdr(b"a/x64/d3d11.dll", raw_size=b"\xff" * 12) + f1 + END)
    A["nonascii_size"] = _gz(_hdr(b"a/x64/d3d11.dll", raw_size=b"\xc3\xa73\0        ") + f1 + END)
    A["signed_chk"] = _gz(_hdr(b"a/x64/\xe9d3d11.dll", 3, signed=True)
                          + _hdr(b"b/x64/d3d11.dll", 3, signed=True) + f1 + END)
    A["bad_utf8_name"] = _gz(_hdr(b"a/\xff\xfe/x64/d3d11.dll", 3) + f1 + END)
    A["v7_dir"] = _gz(_hdr(b"a/x64/d3d11.dll/", 0, typ=b"\0", magic=b"\0" * 8)
                      + _hdr(b"b/x64/d3d11.dll", 3, typ=b"\0", magic=b"\0" * 8) + f1 + END)
    A["prefix_gnu_ignored"] = _gz(_hdr(b"x64/d3d11.dll", 3, prefix=b"zzz", magic=b"ustar  \0") + f1 + END)
    A["huge_size_last"] = _gz(_hdr(b"a/x64/d3d11.dll", 50 * MB) + f1)
    A["huge_size_first"] = _gz(_hdr(b"a/x32/d3d9.dll", 50 * MB) + f1)
    A["no_end_block"] = _gz(_hdr(b"a/x64/d3d11.dll", 3) + f1)
    nb = _gz(_hdr(b"a/x64/d3d11.dll", 3) + f1)
    A["nb_junk"] = nb + b"JUNK"
    A["nb_badcrc"] = nb[:-8] + bytes([nb[-8] ^ 1]) + nb[-7:]
    A["nb_badlen"] = nb[:-4] + struct.pack("<I", 9)
    A["nb_cut_trailer"] = nb[:-3]
    A["first_junk"] = _gz(b"") + b"JUNK"
    A["first_badcrc"] = _gz(b"")[:-8] + b"\1\2\3\4" + _gz(b"")[-4:]
    A["nb_corrupt2"] = nb + b"\x1f\x8b\x08\x00" + b"\0" * 6 + b"\xff\xff\xff\xff"
    mid = bytearray(good_big)
    mid[len(mid) // 2] ^= 0x55
    A["big_corrupt_mid"] = bytes(mid)
    mid2 = bytearray(good_big)
    mid2[len(mid2) // 3] ^= 0xff
    A["big_corrupt_third"] = bytes(mid2)
    text = b"".join(b"line %d of a compressible member\n" % i for i in range(60000))
    zc = bytearray(_gz(_tar([("d/x64/dxgi.dll", text, "file"), ("d/x64/d3d11.dll", text[:5000], "file")])))
    for frac, label in ((0.5, "z_mid"), (0.2, "z_early"), (0.95, "z_late")):
        bad = bytearray(zc)
        for i in range(8):
            bad[int(len(bad) * frac) + i] ^= 0xA5
        A[label] = bytes(bad)
    A["half_header_after"] = _gz(_hdr(b"a/x64/d3d11.dll", 3) + f1 + b"\1" * 200)
    # GNU long names by hand
    ln = b"a/" + b"n" * 120 + b"/x64/d3d11.dll"
    A["L_ok"] = _gz(_hdr(b"././@LongLink", len(ln) + 1, typ=b"L") + _data(ln + b"\0")
                    + _hdr(b"short", 3) + f1 + END)
    A["L_then_eof"] = _gz(_hdr(b"././@LongLink", len(ln) + 1, typ=b"L") + _data(ln + b"\0"))
    A["L_then_zero"] = _gz(_hdr(b"././@LongLink", len(ln) + 1, typ=b"L") + _data(ln + b"\0") + END)
    A["L_then_bad"] = _gz(_hdr(b"././@LongLink", len(ln) + 1, typ=b"L") + _data(ln + b"\0")
                          + b"\1" * 512 + END)
    A["L_dir"] = _gz(_hdr(b"././@LongLink", 20, typ=b"L") + _data(b"q/x64/d3d11.dll//\0")
                     + _hdr(b"d", 0, typ=b"5") + _hdr(b"r/x64/d3d11.dll", 3) + f1 + END)
    A["K_link"] = _gz(_hdr(b"././@LongLink", 10, typ=b"K") + _data(b"t" * 9 + b"\0")
                      + _hdr(b"a/x64/d3d11.dll", 3) + f1 + END)
    A["L_neg"] = _gz(_hdr(b"././@LongLink", raw_size=b"\xff" * 12, typ=b"L") + END)
    A["L_second_bad"] = _gz(_hdr(b"a/x32/d3d9.dll", 3) + f1 + _hdr(b"././@LongLink", 10, typ=b"L")
                            + _data(b"abc\0") + b"\2" * 512 + END)

    # pax by hand
    def pax(recs: bytes, typ=b"x"):
        return _hdr(b"PaxHeader", len(recs), typ=typ) + _data(recs)

    def rec(k: bytes, v: bytes) -> bytes:
        body = b" " + k + b"=" + v + b"\n"
        n = len(body) + 1
        while len(str(n)) + len(body) != n:
            n = len(str(n)) + len(body)
        return str(n).encode() + body
    A["pax_path"] = _gz(pax(rec(b"path", b"z/x64/d3d11.dll///")) + _hdr(b"other", 3) + f1 + END)
    A["pax_size"] = _gz(pax(rec(b"size", b"5")) + _hdr(b"a/x64/d3d11.dll", 3) + _data(b"fives") + END)
    A["pax_size_bad"] = _gz(pax(rec(b"size", b"x5")) + _hdr(b"a/x64/d3d11.dll", 3) + f1 + END)
    A["pax_global"] = _gz(pax(rec(b"path", b"g/x64/d3d11.dll"), typ=b"g")
                          + _hdr(b"m1", 3) + f1 + _hdr(b"m2", 3) + _data(b"two") + END)
    A["pax_global_size"] = _gz(pax(rec(b"size", b"2"), typ=b"g") + _hdr(b"a/x64/d3d11.dll", 3) + f1 + END)
    A["pax_bad_first"] = _gz(pax(b"9 path=x\n") + _hdr(b"a/x64/d3d11.dll", 3) + f1 + END)
    A["pax_bad_second"] = _gz(_hdr(b"a/x64/d3d11.dll", 3) + f1 + pax(b"xx") + _hdr(b"b", 3) + f1 + END)
    A["pax_short_len"] = _gz(pax(b"3 a\n") + _hdr(b"a/x64/d3d11.dll", 3) + f1 + END)
    A["pax_noeq"] = _gz(pax(b"7 abc\n\n") + _hdr(b"a/x64/d3d11.dll", 3) + f1 + END)
    A["pax_long_digits"] = _gz(pax(b"0" * 21 + b"9 a=b\n") + _hdr(b"a/x64/d3d11.dll", 3) + f1 + END)
    A["pax_then_eof"] = _gz(pax(rec(b"path", b"q")))
    A["pax_sparse_name"] = _gz(pax(rec(b"GNU.sparse.name", b"s/x64/d3d11.dll")) + _hdr(b"o", 3) + f1 + END)
    A["pax_sparse_size_bad"] = _gz(pax(rec(b"GNU.sparse.size", b"zz")) + _hdr(b"a/x64/d3d11.dll", 3) + f1 + END)
    A["pax_X"] = _gz(pax(rec(b"path", b"X/x64/d3d11.dll"), typ=b"X") + _hdr(b"o", 3) + f1 + END)
    A["pax_utf8"] = _gz(pax(rec(b"path", "\u00fc/x64/d3d11.dll".encode())) + _hdr(b"o", 3) + f1 + END)
    A["pax_badutf8"] = _gz(pax(rec(b"path", b"\xff/x64/d3d11.dll")) + _hdr(b"o", 3) + f1 + END)
    # old GNU sparse
    A["sparse"] = _gz(_sparse_hdr(b"s/x64/d3d11.dll", 3000, [(1000, 512), (2500, 3)])
                      + _data(b"A" * 512 + b"BBB") + END)
    A["sparse_ext"] = _gz(_sparse_hdr(b"s/x64/d3d11.dll", 6000, [(0, 512)], ext=True)
                          + bytes(_hdr(b"", 0)[:0]) + (b"%011o\0" % 4000 + b"%011o\0" % 4).ljust(504, b"\0") + b"\0" * 8
                          + _data(b"C" * 512 + b"DDDD") + END)
    A["sparse_ext_cut"] = _gz(_sparse_hdr(b"s/x64/d3d11.dll", 6000, [(0, 512)], ext=True) + b"\0" * 100)
    A["sparse_ext_bad"] = _gz(_sparse_hdr(b"s/x64/d3d11.dll", 6000, [(0, 512)], ext=True)
                              + b"zz".ljust(512, b"\0") + _data(b"C" * 512) + END)
    A["sparse_short_data"] = _gz(_sparse_hdr(b"s/x64/d3d11.dll", 3000, [(0, 2000)]) + b"E" * 100)
    return A


EXTRACT_SUFFIXES = ("x64/d3d11.dll", "X64/D3D11.DLL", "x32/d3d9.dll", "x64/dxgi.dll", "x32/d3d8.dll",
                    "d3d11.dll", "x64/nope.dll", "")


def extract_requests(base: Path, A: dict[str, bytes]):
    n = 0
    for name, data in A.items():
        sufs = EXTRACT_SUFFIXES if name in ("good", "big", "two_members") else (
            "x64/d3d11.dll", "x32/d3d9.dll")
        for suf in sufs:
            n += 1
            yield {"op": "extract", "dir": str(base / f"x{n}"),
                   "setup": [{"path": "a.tar.gz", "hex": data.hex()}],
                   "tgz": "a.tar.gz", "suffix": suf, "dest": "out/sub/d.dll"}
    g = A["good"].hex()
    S = [{"path": "a.tar.gz", "hex": g}]
    hostile = [
        ({"dest": "file/d.dll", "setup": S + [{"path": "file", "text": "x"}]}),
        ({"dest": "isdir", "setup": S + [{"path": "isdir", "dir": True}]}),
        ({"dest": "old.dll", "setup": S + [{"path": "old.dll", "text": "old content"}]}),
        ({"tgz": "missing.tar.gz", "setup": S}),
        ({"tgz": "folder", "setup": S + [{"path": "folder", "dir": True}]}),
        ({"dest": "\u00fcn\u00ef/d\u00e9.dll", "setup": S}),
    ]
    for h in hostile:
        n += 1
        r = {"op": "extract", "dir": str(base / f"x{n}"), "setup": h["setup"],
             "tgz": h.get("tgz", "a.tar.gz"), "suffix": "x64/d3d11.dll", "dest": h.get("dest", "d.dll")}
        yield r
    # the real archives in the tool's own cache, read in place, and cut
    for real in sorted((REAL_CACHE / "cache").glob("dxvk-*.tar.gz")):
        # The cache is live: a newer DXVK replaced v3.1 with v3.1.1 halfway
        # through a full run (2026-12-07) and the whole diff died here.
        try:
            blob = real.read_bytes()
        except OSError:
            continue
        cuts = {"whole": blob}
        for frac in (0.05, 0.37, 0.5, 0.81, 0.999):
            cuts[f"cut{frac}"] = blob[:int(len(blob) * frac)]
        for label, data in cuts.items():
            p = base / "real" / f"{real.stem}-{label}.gz"
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(data)
            # (not x32/d3d8.dll: Defender holds that one freshly written - errno 22)
            for suf in ("x64/d3d11.dll", "x32/d3d9.dll", "x64/dxgi.dll", "x32/d3d10core.dll"):
                n += 1
                yield {"op": "extract", "dir": str(base / f"x{n}"), "setup": [],
                       "tgz": str(p), "suffix": suf, "dest": "d.dll"}


# ----------------------------------------------------------------- resolve

def rel(tag, names, **kw):
    r = {"tag_name": tag, "assets": [{"name": n, "browser_download_url": f"https://x/{n}"} for n in names]}
    r.update(kw)
    return r


HOSTILE_RELS = [
    rel("v2.9", ["dxvk-2.9.tar.gz"]),
    rel("v2.9", ["dxvk-native-2.9-steamrt.tar.gz", "dxvk-2.9.tar.gz"]),
    rel("v2.9", ["DXVK-2.9.TAR.GZ"]),
    rel("v2.9", ["dxvk-2.9.zip", "x-dxvk-2.9.tar.gz"]),
    rel("v2.9", ["dxvk-Native-2.9.tar.gz"]),
    rel("v2.9", []),
    {"tag_name": "v1"}, {"assets": [{"name": "dxvk-1.tar.gz", "browser_download_url": "u"}]},
    {"tag_name": 5, "assets": [{"name": "dxvk-1.tar.gz", "browser_download_url": 7}]},
    {"tag_name": None, "assets": [{"name": "dxvk-1.tar.gz", "browser_download_url": None}]},
    {"tag_name": ["a"], "assets": [{"name": "dxvk-1.tar.gz", "browser_download_url": ["u"]}]},
    {"tag_name": "v1", "assets": None}, {"tag_name": "v1", "assets": "dxvk"},
    {"tag_name": "v1", "assets": {"name": "dxvk-1.tar.gz"}}, {"tag_name": "v1", "assets": 3},
    {"tag_name": "v1", "assets": [{"name": 5}]}, {"tag_name": "v1", "assets": [{}]},
    {"tag_name": "v1", "assets": [{"name": "dxvk-1.tar.gz"}]},
    {"tag_name": "v1", "assets": [["dxvk-1.tar.gz"]]}, {"tag_name": "v1", "assets": ["dxvk-1.tar.gz"]},
    {"tag_name": "v1", "assets": [None]}, {"tag_name": "v1", "assets": [{"name": None}]},
    {"tag_name": "v1", "assets": [{"name": "x.zip"}, {"name": 5}]},
    [1, 2], "str", 5, None, {},
    {"tag_name": "\u00e7", "assets": [{"name": "DXVK-\u0130.tar.gz", "browser_download_url": "u"}]},
]


def resolve_requests(base: Path):
    n = 0
    bodies = [json.dumps(r) for r in HOSTILE_RELS]
    if RECORDED_API.is_file():
        bodies.append(RECORDED_API.read_text(encoding="utf8"))
    bodies += ["{bad json", "", "\ufeff{}"]
    for b in bodies:
        n += 1
        yield {"op": "resolve", "dir": str(base / f"r{n}"), "net": {API: _ok(b)}}
    for spec in (_x(E("HTTPError", "Not Found", code=404)), _x(E("HTTPError", "rate", code=403)),
                 _x(E("URLError", reason="down"))):
        n += 1
        yield {"op": "resolve", "dir": str(base / f"r{n}"), "net": {API: spec}}
    # the API down, github.com's pages up (#175)
    n += 1
    gh = "https://github.com/doitsujin/dxvk"
    yield {"op": "resolve", "dir": str(base / f"r{n}"), "net": {
        API: _x(E("URLError", reason="down")),
        f"{gh}/releases/latest": {"status": 200, "url": f"{gh}/releases/tag/v2.9"},
        f"{gh}/releases/expanded_assets/v2.9": _ok(
            f'<a href="/doitsujin/dxvk/releases/download/v2.9/dxvk-2.9.tar.gz">x</a>')}}


# ----------------------------------------------------------------- install

def install_requests(base: Path, A: dict[str, bytes]):
    n = 0
    good = A["good"].hex()
    J = json.dumps(rel("v2.9", ["dxvk-2.9.tar.gz"]))
    U = "https://x/dxvk-2.9.tar.gz"

    def pe_hex(bits, pad=0, blob=b""):
        p = base / "_pe" / f"{bits}-{pad}-{len(blob)}.dll"
        make_pe(p, bits=bits, pad=pad, blob=blob)
        return p.read_bytes().hex()

    big_dxvk = pe_hex(64, pad=MB, blob=b"DXVK")
    big_other = pe_hex(64, pad=MB, blob=b"ENB!")
    s32, s64 = pe_hex(32), pe_hex(64)
    games = {
        "plain": [],
        "existing": [{"path": "g/dxgi.dll", "text": "the game's own dxgi"},
                     {"path": "g/d3d9.dll", "text": "an ENB d3d9"},
                     {"path": "g/d3d8.dll", "text": "a d3d8 wrapper"}],
        "existing_big": [{"path": "g/dxgi.dll", "hex": big_other}],
        "ours_before": [{"path": "g/dxgi.dll", "hex": big_dxvk}, {"path": "g/d3d11.dll", "text": "small DXVK"}],
        "bak_there": [{"path": "g/dxgi.dll", "text": "now"},
                      {"path": "g/dxgi.dll.dlss5-autopilot-backup", "text": "first backup"}],
        "dest_dir": [{"path": "g/d3d11.dll", "dir": True}],
        "bak_dir": [{"path": "g/dxgi.dll", "text": "x"}, {"path": "g/dxgi.dll.dlss5-autopilot-backup", "dir": True}],
        "source32": [{"path": "g/bin/shaderapidx9.dll", "hex": s32}, {"path": "g/bin/d3d9.dll", "text": "old"}],
        "source64": [{"path": "g/bin/win64/shaderapidx9.dll", "hex": s64}, {"path": "g/bin/shaderapidx9.dll", "hex": s32}],
        "source64_only_bin": [{"path": "g/bin/shaderapidx9.dll", "hex": s64}],
        "source_wrong_bits": [{"path": "g/bin/shaderapidx9.dll", "hex": s64},
                              {"path": "g/bin/win64/shaderapidx9.dll", "hex": s32}],
        "source_notpe": [{"path": "g/bin/shaderapidx9.dll", "text": "MZ"}],
        "source_dir": [{"path": "g/bin/shaderapidx9.dll", "dir": True}],
    }
    apis = ("DX11", "DX9", "DX8", "Vulkan", "DX12")
    for gname, files in games.items():
        for api in apis:
            for x64 in (True, False):
                n += 1
                yield {"op": "install", "dir": str(base / f"i{n}"), "game": "g", "x64": x64, "api": api,
                       "setup": [{"path": "g", "dir": True}] + files,
                       "net": {API: _ok(J), U: _ok(hx=good)}}
    # an existing file that cannot be read: the backup fails, the install goes on
    for x64 in (True, False):
        n += 1
        yield {"op": "install", "dir": str(base / f"i{n}"), "game": "g", "x64": x64, "api": "DX11",
               "setup": [{"path": "g/dxgi.dll", "text": "locked"}], "deny": ["g/dxgi.dll"],
               "net": {API: _ok(J), U: _ok(hx=good)}}
    # archives missing members, broken, absent; the cache already holding one
    for arch in ("x64only", "no_dxgi", "not_gzip_text", "big_cut50", "empty", "sym_only"):
        for api, x64 in (("DX11", True), ("DX11", False), ("DX8", False)):
            n += 1
            yield {"op": "install", "dir": str(base / f"i{n}"), "game": "g", "x64": x64, "api": api,
                   "setup": [{"path": "g/dxgi.dll", "text": "orig"}],
                   "net": {API: _ok(J), U: _ok(hx=A[arch].hex())}}
    n += 1
    yield {"op": "install", "dir": str(base / f"i{n}"), "game": "g", "x64": True, "api": "DX11",
           "setup": [{"path": "cache/dxvk-v2.9.tar.gz", "hex": good}], "net": {API: _ok(J)}}
    n += 1
    yield {"op": "install", "dir": str(base / f"i{n}"), "game": "g", "x64": True, "api": "DX11",
           "setup": [{"path": "cache/dxvk-v2.9.tar.gz", "text": "<html>"}],
           "net": {API: _ok(J), U: _ok(hx=good)}}
    for spec in (_x(E("HTTPError", "Not Found", code=404)), _x(E("URLError", reason="down"))):
        n += 1
        yield {"op": "install", "dir": str(base / f"i{n}"), "game": "g", "x64": True, "api": "DX11",
               "setup": [], "net": {API: _ok(J), U: spec}}
    for body in (json.dumps({"tag_name": 7, "assets": [{"name": "dxvk-7.tar.gz", "browser_download_url": U}]}),
                 json.dumps({"assets": [{"name": "dxvk-7.tar.gz", "browser_download_url": U}]}),
                 json.dumps({"tag_name": "../up", "assets": [{"name": "dxvk-7.tar.gz", "browser_download_url": U}]}),
                 json.dumps({"tag_name": "v1", "assets": [{"name": "dxvk-7.tar.gz", "browser_download_url": 5}]}),
                 "{}"):
        n += 1
        yield {"op": "install", "dir": str(base / f"i{n}"), "game": "g", "x64": True, "api": "DX11",
               "setup": [], "net": {API: _ok(body), U: _ok(hx=good)}}
    # the real archive, end to end
    for real in sorted((REAL_CACHE / "cache").glob("dxvk-*.tar.gz"))[-1:]:
        blob = real.read_bytes().hex()
        for api, x64 in (("DX11", True), ("DX9", False)):
            n += 1
            yield {"op": "install", "dir": str(base / f"i{n}"), "game": "g", "x64": x64, "api": api,
                   "setup": [{"path": "g/dxgi.dll", "text": "orig"}],
                   "net": {API: _ok(J), U: _ok(hx=blob)}}


# ----------------------------------------------------------------- plain

NAMES = ["mgsvtpp.exe", "MGSVTPP.EXE", r"C:\Games\MGS\mgsvmgo.exe", "D:/x/mgsgzs.exe", "mgsgzs.exe.bak",
         "game.exe", "a.tar.gz", ".exe", "noext", "", "C:\\", "dir/", "x.", "\u00d6l\u00fcm.exe",
         "trail .exe ", "..", "C:mgsvtpp.exe", r"\\srv\share\mgsvtpp.exe"]


def plain_requests(base: Path, games: list[Path]):
    yield {"op": "consts"}
    for a in ("DX11", "DX9", "DX8", "Vulkan", "DX12", "", "dx11", "DX9 "):
        yield {"op": "files_for", "api": a}
    for nm in NAMES + [None]:
        yield {"op": "wanted", "exe": nm}
        yield {"op": "logs_for", "exe": nm}
    # target_dir fixtures
    T = base / "td"
    cases = {
        "src32": {"bin/shaderapidx9.dll": 32},
        "src64": {"bin/win64/shaderapidx9.dll": 64},
        "both": {"bin/win64/shaderapidx9.dll": 64, "bin/shaderapidx9.dll": 32},
        "bin64in_bin": {"bin/shaderapidx9.dll": 64},
        "wrongwin64": {"bin/win64/shaderapidx9.dll": 32},
        "notpe": {"bin/shaderapidx9.dll": "text"},
        "isdir": {"bin/shaderapidx9.dll": "dir"},
        "upper": {"BIN/SHADERAPIDX9.DLL": 32},
        "none": {},
    }
    for name, files in cases.items():
        d = T / name
        d.mkdir(parents=True, exist_ok=True)
        for rel_, kind in files.items():
            p = d / rel_
            if kind == "dir":
                p.mkdir(parents=True, exist_ok=True)
            elif kind == "text":
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text("MZ nope")
            else:
                make_pe(p, bits=kind)
        for api in ("DX9", "DX11", "DX8", "dx9"):
            for x64 in (True, False):
                yield {"op": "target_dir", "dir": str(d), "x64": x64, "api": api}
    yield {"op": "target_dir", "dir": str(T / "missing"), "x64": True, "api": "DX9"}
    # is_dxvk fixtures
    D = base / "isd"
    D.mkdir(parents=True, exist_ok=True)
    (D / "small").write_bytes(b"DXVK" * 10)
    (D / "big").write_bytes(b"\0" * MB + b"DXVK")
    (D / "big_no").write_bytes(b"\0" * (MB + 10))
    (D / "edge").write_bytes(b"\0" * (MB - 4) + b"DXVK")
    (D / "edge1").write_bytes(b"DXVK" + b"\0" * (MB - 4))
    (D / "split").write_bytes(b"\0" * MB + b"DX" + b"\0" + b"VK")
    (D / "lower").write_bytes(b"\0" * MB + b"dxvk")
    (D / "dir").mkdir(exist_ok=True)
    for p in sorted(D.iterdir()):
        yield {"op": "is_dxvk", "path": str(p)}
    yield {"op": "is_dxvk", "path": str(D / "missing")}
    for real in sorted((REAL_CACHE / "cache").glob("dxvk-*.tar.gz")):
        yield {"op": "is_dxvk", "path": str(real)}
    # this machine's games, read only
    for g in games:
        try:
            exes = pe.find_game_exes(g)[:4]
        except Exception:
            exes = []
        for exe in exes:
            yield {"op": "wanted", "exe": str(exe)}
            yield {"op": "logs_for", "exe": str(exe)}
            for api in ("DX9", "DX11", "DX8"):
                for x64 in (True, False):
                    yield {"op": "target_dir", "dir": str(exe.parent), "x64": x64, "api": api}
            try:
                dlls = sorted(p for p in exe.parent.iterdir() if p.suffix.lower() == ".dll")[:15]
            except OSError:
                dlls = []
            for sub in ("bin", "bin/win64"):
                q = exe.parent / sub / "shaderapidx9.dll"
                if q.is_file():
                    dlls.append(q)
            for dll in dlls:
                yield {"op": "is_dxvk", "path": str(dll)}


def requests(base: Path, games: list[Path]):
    A = archives()
    yield from plain_requests(base, games)
    yield from resolve_requests(base)
    yield from extract_requests(base, A)
    yield from install_requests(base, A)


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
#   dxvk-sparse  a cut old-GNU sparse extension block is ReadError ("unexpected
#                end of data"), not tarfile's IndexError
#   net-gz       (rustdiff/net) the downloaded tar.gz is decoded to its end
#                before it is cached
import contextlib  # noqa: E402
import tarfile as _tarfile  # noqa: E402

from . import net as _netdiff  # noqa: E402

_PROC = _tarfile.TarInfo._proc_sparse


def _proc_sparse_fixed(self, tarfile):
    structs, isextended, origsize = self._sparse_structs
    del self._sparse_structs
    while isextended:
        buf = tarfile.fileobj.read(_tarfile.BLOCKSIZE)
        if len(buf) < _tarfile.BLOCKSIZE:
            raise _tarfile.ReadError("unexpected end of data")
        pos = 0
        for i in range(21):
            try:
                offset = _tarfile.nti(buf[pos:pos + 12])
                numbytes = _tarfile.nti(buf[pos + 12:pos + 24])
            except ValueError:
                break
            if offset and numbytes:
                structs.append((offset, numbytes))
            pos += 24
        isextended = bool(buf[504])
    self.sparse = structs
    self.offset_data = tarfile.fileobj.tell()
    tarfile.offset = self.offset_data + self._block(self.size)
    self.size = origsize
    return self


@contextlib.contextmanager
def _sparse():
    _tarfile.TarInfo._proc_sparse = _proc_sparse_fixed
    try:
        yield
    finally:
        _tarfile.TarInfo._proc_sparse = _PROC


def py_fixed(req):
    if req.get("op") not in ("extract", "install"):
        return None
    orig = py_answer(req)
    with _netdiff.twin():
        only_gz = py_answer(req)
        with _sparse():
            ans = py_answer(req)
    return {"id": "net-gz" if only_gz != orig else "dxvk-sparse", "ans": ans}


def FIXED(base):
    A = archives()
    if "sparse_ext_cut" not in A:
        return []
    req = {"op": "extract", "dir": str(base / "fixsparse"), "tgz": "a.tar.gz", "suffix": "s/x64/d3d11.dll",
           "setup": [{"path": "a.tar.gz", "hex": A["sparse_ext_cut"].hex()}], "dest": "o/d3d11.dll"}
    a, tw = py_answer(req), py_fixed(req)["ans"]
    assert a.get("err") == "IndexError" and tw.get("err") == "ReadError", (a, tw)
    return [{"id": "dxvk-sparse", "req": req, "py": a, "rs": tw}]
