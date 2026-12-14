r"""core/net.py against the port: the TLS and connection-failure wording,
disk-full messages, the cache's content checks, download's retry/resume
decisions on a fake network, zip reading and extraction (traversal, links,
duplicate names, cp437/UTF-8 names, encrypted/corrupt members), inside().

Nothing here touches the network or the real cache: urllib's urlopen and
time.sleep are replaced for the duration of one question, and net.CACHE
points into the fixture folder. Each request carries its own scratch
folder ("dir") and the files to build there ("setup"); both sides wipe and
rebuild it, so the Python run and the Rust run start from the same disk.
"""
from __future__ import annotations

import http.client
import io
import json
import os
import shutil
import socket
import ssl
import struct
import subprocess
import time
import urllib.error
import urllib.request
import zipfile
import zlib
from pathlib import Path

from core import net, sources

# ----------------------------------------------------------------- fake network

_OS = {c.__name__: c for c in (OSError, TimeoutError, ConnectionResetError,
                               ConnectionAbortedError, ConnectionRefusedError,
                               PermissionError, FileNotFoundError, BrokenPipeError)}
_PLAIN = {"SSLError": ssl.SSLError, "SSLCertVerificationError": ssl.SSLCertVerificationError,
          "SSLEOFError": ssl.SSLEOFError, "RemoteDisconnected": http.client.RemoteDisconnected,
          "ValueError": ValueError, "RuntimeError": RuntimeError}


def _body(spec: dict) -> bytes:
    if "hex" in spec:
        return bytes.fromhex(spec["hex"])
    return spec.get("body", "").encode("utf-8")


def build_exc(e: dict) -> BaseException:
    cls, msg = e["cls"], e.get("msg", "")
    if cls == "HTTPError":
        x = urllib.error.HTTPError("u", e.get("code", 500), msg, {}, io.BytesIO(_body(e)))
    elif cls == "URLError":
        r = e.get("reason")
        x = urllib.error.URLError(build_exc(r) if isinstance(r, dict) else (r or ""))
    elif cls == "IncompleteRead":
        x = http.client.IncompleteRead(b"x" * e.get("partial", 0), e.get("expected"))
    elif cls == "gaierror":
        x = socket.gaierror(e.get("errno"), msg)
    elif cls in _PLAIN:
        x = _PLAIN[cls](1, msg) if cls.startswith("SSL") else _PLAIN[cls](msg)
    elif cls in _OS:
        C = _OS[cls]
        if e.get("winerror") is not None:
            x = C(e.get("errno"), msg, None, e["winerror"])
        elif e.get("errno") is not None:
            x = C(e["errno"], msg)
        else:
            x = C(msg)
    else:
        raise AssertionError(f"no such fixture exception {cls}")
    assert type(x).__name__ == cls, (type(x).__name__, cls)
    if e.get("filename"):
        x.filename = e["filename"]
    return x


def build_chain(items: list) -> BaseException | None:
    cur = None
    for it in reversed(items):
        x = build_exc(it)
        if cur is not None:
            x.__cause__ = cur
        cur = x
    return cur


class _Headers:
    def __init__(self, h: dict):
        self.h = {k.lower(): str(v) for k, v in h.items()}

    def get(self, k, default=None):
        return self.h.get(k.lower(), default)


class _Resp:
    def __init__(self, spec: dict, url: str):
        self.status = spec.get("status", 200)
        self.headers = _Headers(spec.get("headers", {}))
        self._url = spec.get("url", url)
        self.b = io.BytesIO(_body(spec))
        self.read_exc = build_exc(spec["read_exc"]) if "read_exc" in spec else None

    def geturl(self):
        return self._url

    def read(self, n=-1):
        if n is None or n < 0:
            data = self.b.read()
            if self.read_exc is not None:
                e, self.read_exc = self.read_exc, None
                raise e
            return data
        data = self.b.read(n)
        if not data and self.read_exc is not None:
            e, self.read_exc = self.read_exc, None
            raise e
        return data

    def __enter__(self):
        return self

    def __exit__(self, *a):
        return False


class FakeNet:
    def __init__(self, table: dict, default: dict | None):
        self.table = table or {}
        self.default = default or {"exc": {"cls": "URLError", "reason": "no such host in the fixture"}}
        self.count: dict[str, int] = {}
        self.calls: list = []
        self.sleeps: list = []

    def urlopen(self, req, timeout=None, context=None):
        url = req.full_url
        heads = sorted((k.lower(), v) for k, v in req.header_items())
        self.calls.append({"method": req.get_method(), "url": url,
                           "headers": [list(h) for h in heads], "timeout": float(timeout)})
        n = self.count.get(url, 0)
        self.count[url] = n + 1
        spec = self.table.get(url)
        if isinstance(spec, list) and spec:
            spec = spec[min(n, len(spec) - 1)]
        elif not isinstance(spec, dict):
            spec = self.default
        if "exc" in spec:
            raise build_exc(spec["exc"])
        return _Resp(spec, url)

    def sleep(self, s):
        self.sleeps.append(float(s))


def setup(req: dict) -> Path | None:
    d = req.get("dir")
    if not d:
        return None
    d = Path(d)
    shutil.rmtree(d, ignore_errors=True)
    d.mkdir(parents=True, exist_ok=True)
    for it in req.get("setup", []):
        p = d / it["path"]
        if it.get("dir"):
            p.mkdir(parents=True, exist_ok=True)
            continue
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(bytes.fromhex(it["hex"]) if "hex" in it else it.get("text", "").encode("utf-8"))
        if "age" in it:
            t = time.time() - it["age"]
            os.utime(p, (t, t))
        if it.get("attrs"):
            # hidden (2) / system (4): open(p, "wb") is refused on them
            import ctypes
            ctypes.windll.kernel32.SetFileAttributesW(str(p), it["attrs"])
    return d


def listing(d: Path | None) -> list:
    import hashlib
    out = []
    if d is None:
        return out
    for root, _dirs, files in os.walk(d):
        for f in files:
            p = Path(root) / f
            b = p.read_bytes()
            out.append([str(p.relative_to(d)).replace("\\", "/"), len(b),
                        hashlib.sha256(b).hexdigest()[:16]])
    return sorted(out)


def err(e: BaseException) -> dict:
    cls = type(e).__name__
    if getattr(e, "filename", None) and not isinstance(e, urllib.error.HTTPError):
        msg = None
    elif cls == "error":
        msg = str(e).split(":")[0]
    else:
        msg = str(e)
    return {"err": cls, "msg": msg}


def pairs(d: dict) -> list:
    return [[k, v] for k, v in d.items()]


def run(req: dict, fn):
    """fn() under the fake network and scratch caches; the full answer."""
    d = setup(req)
    fake = FakeNet(req.get("net"), req.get("default"))
    saved = (urllib.request.urlopen, time.sleep, net.CACHE, sources._API_CACHE,
             sources.last_fallback, sources._CATALOG_CACHE, sources._NVIDIA_CACHE)
    urllib.request.urlopen = fake.urlopen
    time.sleep = fake.sleep
    base = d if d is not None else Path(".")
    net.CACHE = base / "cache"
    sources._API_CACHE = base / "api"
    sources.last_fallback = None
    sources._CATALOG_CACHE = None
    sources._NVIDIA_CACHE = None
    try:
        try:
            out = {"ok": fn()}
        except Exception as e:      # an exception is an answer too
            out = err(e)
            if req.get("want_filename"):
                f = getattr(e, "filename", None)
                out["filename"] = None if f is None else str(f).replace(str(d), "{dir}")
        out["calls"] = fake.calls
        out["sleeps"] = fake.sleeps
        out["fallback"] = sources.last_fallback
        out["files"] = listing(d)
    finally:
        (urllib.request.urlopen, time.sleep, net.CACHE, sources._API_CACHE,
         sources.last_fallback, sources._CATALOG_CACHE, sources._NVIDIA_CACHE) = saved
    return out


def plain(fn):
    try:
        return {"ok": fn()}
    except Exception as e:
        return err(e)


# ----------------------------------------------------------------- zip fixtures

def raw_zip(entries: list[dict], comment: bytes = b"", junk_before: bytes = b"") -> bytes:
    """A zip written by hand, so names, flags, CRCs and headers can lie."""
    out = bytearray(junk_before)
    cd = bytearray()
    for e in entries:
        name = e["name"] if isinstance(e["name"], bytes) else e["name"].encode("utf-8")
        data = e.get("data", b"")
        method = e.get("method", 0)
        comp = zlib.compress(data)[2:-4] if method == 8 else data
        if "comp" in e:
            comp = e["comp"]
        crc = e.get("crc", zlib.crc32(data))
        flags = e.get("flags", 0)
        ver = e.get("version", 20)
        extra = e.get("extra", b"")
        lname = e.get("local_name", name)
        lmagic = e.get("local_magic", b"PK\x03\x04")
        off = len(out) - len(junk_before) if e.get("offset_relative") else len(out)
        out += lmagic + struct.pack("<HHHHHIIIHH", ver, flags, method, 0, 0x21, crc,
                                    len(comp), e.get("size", len(data)), len(lname), 0)
        out += lname + comp
        cd += b"PK\x01\x02" + struct.pack("<HHHHHHIIIHHHHHII", 0x0314, ver, flags, method,
                                           0, 0x21, crc, len(comp), e.get("size", len(data)),
                                           len(name), len(extra), 0, 0, 0,
                                           e.get("attr", 0), off)
        cd += name + extra
    cd_off = len(out)
    out += cd
    out += b"PK\x05\x06" + struct.pack("<HHHHIIH", 0, 0, len(entries), len(entries),
                                        len(cd), cd_off, len(comment)) + comment
    return bytes(out)


def _u7075(name_raw: bytes, uni: str) -> bytes:
    data = struct.pack("<BL", 1, zlib.crc32(name_raw)) + uni.encode("utf-8")
    return struct.pack("<HH", 0x7075, len(data)) + data


def zip_fixtures(z: Path) -> dict[str, Path]:
    z.mkdir(parents=True, exist_ok=True)
    F: dict[str, Path] = {}

    def put(name, data):
        p = z / name
        p.write_bytes(data)
        F[name] = p

    p = z / "normal.zip"
    with zipfile.ZipFile(p, "w") as zf:
        zf.writestr("LumeniteFX-mainline/", b"")
        zf.writestr("LumeniteFX-mainline/Shaders/", b"")
        zf.writestr("LumeniteFX-mainline/Shaders/a.fx", b"fx a" * 100,
                    compress_type=zipfile.ZIP_DEFLATED)
        zf.writestr("LumeniteFX-mainline/Shaders/B.FXH", b"fxh b")
        zf.writestr("LumeniteFX-mainline/Shaders/sub/c.fx", b"deep")
        zf.writestr("LumeniteFX-mainline/Shaders/x.pdb", b"pdb")
        zf.writestr("LumeniteFX-mainline/Textures/t.png", b"\x89PNG" + bytes(range(256)) * 50,
                    compress_type=zipfile.ZIP_DEFLATED)
        zf.writestr("LumeniteFX-mainline/README.md", b"readme")
        zf.writestr("REFramework/dinput8.dll", b"MZ REFramework" + b"\0" * 2000,
                    compress_type=zipfile.ZIP_DEFLATED)
        zf.writestr("toplevel.txt", b"top")
        zf.writestr("\u00d6l\u00fcm/Shaders/\u015fey.fx", b"unicode")
    F["normal.zip"] = p
    p = z / "comment.zip"
    with zipfile.ZipFile(p, "w") as zf:
        zf.comment = b"a comment" * 50
        zf.writestr("x/y.dll", b"MZ")
    F["comment.zip"] = p
    p = z / "z64.zip"
    with zipfile.ZipFile(p, "w") as zf:
        with zf.open("big/one.bin", "w", force_zip64=True) as f:
            f.write(b"zip64 member")
    F["z64.zip"] = p
    p = z / "dupes.zip"
    import warnings
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        with zipfile.ZipFile(p, "w") as zf:
            zf.writestr("R/Shaders/d.fx", b"first")
            zf.writestr("R/Shaders/d.fx", b"second copy")
            zf.writestr("R/d.dll", b"MZ first")
            zf.writestr("R/D.DLL", b"MZ upper")
    F["dupes.zip"] = p

    put("traversal.zip", raw_zip([
        {"name": "ok.txt", "data": b"ok"},
        {"name": "../evil.txt", "data": b"evil"},
        {"name": "a/../../evil2.txt", "data": b"evil2"},
    ]))
    put("absolute.zip", raw_zip([{"name": "/abs.txt", "data": b"a"}]))
    put("drive.zip", raw_zip([{"name": "C:/drive.txt", "data": b"d"}]))
    put("backslash.zip", raw_zip([{"name": "R\\Shaders\\bs.fx", "data": b"bs"},
                                  {"name": "R\\..\\..\\out.txt", "data": b"o"}]))
    put("symlink.zip", raw_zip([{"name": "ok.txt", "data": b"ok"},
                                {"name": "link", "data": b"/etc/passwd", "attr": 0o120777 << 16}]))
    put("cp437.zip", raw_zip([{"name": b"R/Shaders/caf\x82.fx", "data": b"cp437"},
                              {"name": "R/Shaders/\u00e7ok.fx".encode("utf-8"), "data": b"u8",
                               "flags": 0x800}]))
    raw_name = b"R/Shaders/old.fx"
    put("u7075.zip", raw_zip([{"name": raw_name, "data": b"uni",
                               "extra": _u7075(raw_name, "R/Shaders/n\u00e9w.fx")}]))
    put("badutf8.zip", raw_zip([{"name": b"R/\xff\xfe.fx", "data": b"x", "flags": 0x800}]))
    put("nul.zip", raw_zip([{"name": b"R/Shaders/a\x00b.fx", "data": b"nul"}]))
    put("illegal.zip", raw_zip([{"name": "R/Shaders/a:b|c?.fx", "data": b"ill"},
                                {"name": "dir. /x. ", "data": b"dots"},
                                {"name": "./R/./y.txt", "data": b"y"}]))
    put("encrypted.zip", raw_zip([{"name": "R/Shaders/e.fx", "data": b"enc", "flags": 1}]))
    put("badcrc.zip", raw_zip([{"name": "R/Shaders/c.fx", "data": b"crc", "crc": 1234}]))
    put("badcrc_deflate.zip", raw_zip([{"name": "R/Shaders/c.fx", "data": b"crc" * 50,
                                        "method": 8, "crc": 99}]))
    put("method99.zip", raw_zip([{"name": "R/Shaders/m.fx", "data": b"m", "method": 99}]))
    put("version.zip", raw_zip([{"name": "R/v.fx", "data": b"v", "version": 64}]))
    put("version255.zip", raw_zip([{"name": "R/v.fx", "data": b"v", "version": 255}]))
    put("namemismatch.zip", raw_zip([{"name": "R/Shaders/n.fx", "data": b"n",
                                      "local_name": b"R/Shaders/other.fx"}]))
    put("badlocal.zip", raw_zip([{"name": "R/Shaders/l.fx", "data": b"l",
                                  "local_magic": b"XX\x03\x04"}]))
    put("baddeflate.zip", raw_zip([{"name": "R/Shaders/z.fx", "data": b"zz", "method": 8,
                                    "comp": b"\xff\xff\xff\xff"}]))
    put("shortdeflate.zip", raw_zip([{"name": "R/Shaders/z.fx", "data": b"abc" * 1000,
                                      "method": 8, "comp": zlib.compress(b"abc" * 1000)[2:30]}]))
    put("empty.zip", raw_zip([]))
    put("prefixed.zip", raw_zip([{"name": "R/Shaders/p.fx", "data": b"p"}],
                                junk_before=b"MZ stub" * 30))
    put("extra_corrupt.zip", raw_zip([{"name": "R/e.fx", "data": b"e",
                                       "extra": b"\x01\x00\xff\x00"}]))
    put("dirs_only.zip", raw_zip([{"name": "R/"}, {"name": "R/Shaders/"}]))
    put("emptyname.zip", raw_zip([{"name": "..", "data": b"x"}]))
    good = (z / "normal.zip").read_bytes()
    put("truncated.zip", good[: len(good) // 2])
    put("eocd_only.zip", b"PK\x05\x06" + b"\0" * 18)
    put("notzip.zip", b"<html>captive portal</html>")
    put("magic_nodir.zip", b"PK\x03\x04" + b"\0" * 60)
    put("multidisk.zip", b"PK\x06\x07" + struct.pack("<IQI", 1, 0, 2)
        + b"PK\x05\x06" + b"\0" * 18)
    put("empty.bin", b"")
    put("dll_ok.dll", b"MZ\x90\x00")
    put("dll_bad.DLL", b"<html>")
    put("sevenz.7z", b"7z\xbc\xaf\x27\x1c\x00\x04")
    put("sevenz_bad.7z", b"PK\x03\x04")
    put("addon.addon64", b"MZ")
    put("addon_bad.addon32", b"\x00")
    put("text.txt", b"hello")
    return F


# ----------------------------------------------------------------- answers

def _paths(req, *keys):
    return [Path(req[k]) if req.get(k) is not None else None for k in keys]


def py_answer(req: dict):
    op = req["op"]
    if op == "human":
        return plain(lambda: net.human(req["n"]))
    if op == "untrusted":
        def f():
            u = net.untrusted(req["name"], RuntimeError(req["text"]))
            return [type(u).__name__, str(u)] if u else None
        return plain(f)
    if op == "net_kind":
        if "text" in req:
            return plain(lambda: net.net_kind(req["text"]))
        return plain(lambda: net.net_kind(build_exc(req["exc"])))
    if op == "net_explain":
        return plain(lambda: list(net.net_explain(req["kind"], req["host"])))
    if op == "unreachable":
        def f():
            u = net.unreachable(req["host"], build_exc(req["exc"]))
            return [type(u).__name__, str(u)] if u else None
        return plain(f)
    if op == "is_disk_full":
        return plain(lambda: net.is_disk_full(build_chain(req["chain"])))
    if op == "disk_full_message":
        return plain(lambda: net.disk_full_message(build_chain(req["chain"]), req.get("game_dir"),
                                                   req.get("cache_dir")))
    if op == "looks_right":
        return plain(lambda: net._looks_right(Path(req["path"]), req["suffix"]))
    if op == "sha256":
        return plain(lambda: net.sha256(Path(req["path"])))
    if op == "inside":
        return plain(lambda: str(net.inside(req["root"], req["rel"], req.get("absolute_ok", False))))
    if op == "zip_members":
        return plain(lambda: net.zip_members(Path(req["zip"])))

    def go():
        if op == "unzip_inside":
            return net.unzip_inside(Path(req["zip"]), Path(req["dest"]))
        if op == "refuse_links":
            return net.refuse_links(Path(req["root"]))
        if op == "extract_one":
            return net.extract_one(Path(req["zip"]), req["suffix"], Path(req["dest"]))
        if op == "extract_tree":
            ext = tuple(req["only_ext"]) if req.get("only_ext") is not None else None
            names = tuple(req["only_names"]) if req.get("only_names") is not None else None
            return [str(p) for p in net.extract_tree(Path(req["zip"]), req["inner"], req["dest_dir"],
                                                     Path(req["out_root"]), ext, names)]
        if op == "download":
            prog = []
            cb = None if req.get("progress") is False else (lambda d, t: prog.append([d, t]))
            p = net.download(req["url"], req["name"], cb, req.get("force", False),
                             req.get("attempts", 4))
            return [str(p), prog]
        if op == "fetch_text":
            return net.fetch_text(req["url"]).decode("utf8", "replace")
        if op == "json_get":
            return net.json_get(req["url"])
        if op == "cache_size":
            return net.cache_size()
        if op == "clear_cache":
            return net.clear_cache()
        if op == "cache_dir":
            return str(net.cache_dir())
        raise AssertionError(f"unknown op {op}")
    return run(req, go)


# ----------------------------------------------------------------- questions

def E(cls, msg="", **kw):
    return dict(cls=cls, msg=msg, **kw)


CVF = "[SSL: CERTIFICATE_VERIFY_FAILED] certificate verify failed: "
CERT_TEXTS = [
    CVF + "Hostname mismatch, certificate is not valid for 'api.github.com'. (_ssl.c:1028)",
    CVF + "IP address mismatch, certificate is not valid for '1.2.3.4'. (_ssl.c:1028)",
    CVF + "certificate has expired (_ssl.c:1028)",
    CVF + "certificate is not yet valid (_ssl.c:1028)",
    CVF + "self signed certificate in certificate chain (_ssl.c:1028)",
    CVF + "self-signed certificate (_ssl.c:1028)",
    CVF + "unable to get local issuer certificate (_ssl.c:1028)",
    CVF + "CERTIFICATE IS NOT VALID FOR 'X'",
    "certificate_verify_failed lower case only",
    "nothing about certificates",
    "",
]

EXCS = [
    E("URLError", reason=E("PermissionError", "An attempt was made to access a socket", winerror=10013)),
    E("PermissionError", "blocked", winerror=10013),
    E("URLError", reason=E("gaierror", "getaddrinfo failed", errno=11001)),
    E("URLError", reason=E("gaierror", "getaddrinfo failed", errno=11004)),
    E("URLError", reason=E("ConnectionRefusedError", "No connection could be made", winerror=10061)),
    E("URLError", reason=E("TimeoutError", "timed out")),
    E("TimeoutError", "timed out"),
    E("TimeoutError", "The read operation timed out"),
    E("ConnectionResetError", "An existing connection was forcibly closed", winerror=10054),
    E("ConnectionAbortedError", "aborted", winerror=10053),
    E("SSLEOFError", "[SSL: UNEXPECTED_EOF_WHILE_READING] EOF occurred in violation of protocol (_ssl.c:1028)"),
    E("SSLError", "[SSL: DECRYPTION_FAILED_OR_BAD_RECORD_MAC] decryption failed or bad record mac (_ssl.c:2580)"),
    E("SSLCertVerificationError", CERT_TEXTS[0]),
    E("URLError", reason=E("SSLCertVerificationError", CERT_TEXTS[2])),
    E("URLError", reason=E("SSLCertVerificationError", CERT_TEXTS[6])),
    E("IncompleteRead", partial=10, expected=90),
    E("IncompleteRead", partial=3),
    E("RemoteDisconnected", "Remote end closed connection without response"),
    E("URLError", reason=E("RemoteDisconnected", "Remote end closed connection without response")),
    E("URLError", reason="unknown url type: c"),
    E("URLError", reason="[WinError 10060] connection attempt failed"),
    E("HTTPError", "Service Unavailable", code=503),
    E("HTTPError", "timed out", code=408),
    E("OSError", "No space left on device", errno=28),
    E("OSError", "There is not enough space on the disk", winerror=112),
    E("ValueError", "invalid literal"),
    E("RuntimeError", "name or service not known"),
    E("URLError", reason=E("OSError", "Ein Verbindungsversuch ist fehlgeschlagen", winerror=10065)),
]


def _junction(link: Path, target: Path) -> bool:
    link.parent.mkdir(parents=True, exist_ok=True)
    target.mkdir(parents=True, exist_ok=True)
    r = subprocess.run(["cmd", "/c", "mklink", "/J", str(link), str(target)],
                       capture_output=True)
    return r.returncode == 0


def requests(base: Path, games: list[Path]):
    for n in (0, 1, 512, 1023, 1023.5, 1024, 1536, 2560, 3584, 1048575, 1048576, 1572864,
              10 * 1024 ** 2 + 51 * 1024, 5e9, 1e13, 0.5, 1.5, 2.5, -5, 1024 ** 3 * 1.05,
              123456789, 999.5, 1024 * 1024 * 1023.99):
        yield {"op": "human", "n": n}
    for t in CERT_TEXTS:
        for name in ("api.github.com", "github.com/x/y", "", "/x", "reshade.me"):
            yield {"op": "untrusted", "name": name, "text": t}
    for t in CERT_TEXTS + ["[WinError 10013] x", "getaddrinfo failed", "Remote end closed",
                           "incompleteread", "WinError 10054", "timed out", "TimeoutError",
                           "ConnectionRefused", "name or service not known", "winerror 11004"]:
        yield {"op": "net_kind", "text": t}
    for e in EXCS:
        yield {"op": "net_kind", "exc": e}
        for host in ("api.github.com", ""):
            yield {"op": "unreachable", "host": host, "exc": e}
    for k in ("blocked", "cut", "dns", "refused", "timeout", "", "other"):
        for h in ("", "github.com"):
            yield {"op": "net_explain", "kind": k, "host": h}

    full = E("OSError", "No space left on device", errno=28)
    chains = [
        [full], [E("OSError", "x", winerror=112)], [E("OSError", "x", winerror=39)],
        [E("RuntimeError", "wrapped"), full],
        [E("RuntimeError", "a")] * 7 + [full],
        [E("RuntimeError", "a")] * 8 + [full],
        [E("ValueError", "no")], [E("OSError", "other", errno=5)],
        [E("PermissionError", "denied", winerror=5)],
        [dict(full, filename="C:\\Windows\\x.dll")],
        [E("RuntimeError", "w"), dict(full, filename="Z:\\nowhere\\x")],
        [E("RuntimeError", "w"), dict(full, filename="relative\\x.dll")],
    ]
    for c in chains:
        yield {"op": "is_disk_full", "chain": c}
    for c in chains[:1] + chains[9:]:
        for g, cd in ((None, None), ("C:\\Games\\X", None), (None, "C:\\cache"),
                      ("C:\\Games", "Z:\\cache"), ("", ""), ("rel\\dir", None)):
            yield {"op": "disk_full_message", "chain": c, "game_dir": g, "cache_dir": cd}

    zf = zip_fixtures(base / "zips")
    for name, p in zf.items():
        for suf in (p.suffix, ".zip", ".ZIP", ".dll", ".7z", ".addon64", ".txt", ""):
            yield {"op": "looks_right", "path": str(p), "suffix": suf}
        yield {"op": "sha256", "path": str(p)}
    yield {"op": "looks_right", "path": str(base / "missing.zip"), "suffix": ".zip"}
    yield {"op": "looks_right", "path": str(base / "zips"), "suffix": ".zip"}
    yield {"op": "sha256", "path": str(base / "missing.bin")}
    yield {"op": "sha256", "path": str(base / "zips")}

    # inside()
    root = base / "root"
    (root / "sub" / "deeper").mkdir(parents=True, exist_ok=True)
    (root / "Mixed Case").mkdir(exist_ok=True)
    outside = base / "outside"
    outside.mkdir(exist_ok=True)
    have_j = _junction(root / "jout", outside)
    _junction(root / "jin", root / "sub")
    rels = ["a/b", "a\\b", "../x", "a/../../x", "/abs", "\\abs", "C:/x", "C:x", "D:\\x",
            "//server/share/x", "", ".", "a/./b", "x/..", "..", "sub/../sub/deeper",
            "\u00d6l\u00fcm/x", "SUB/DEEPER/f", "mixed case/x", "a. /b ", "jout/x", "jin/x",
            "jout", "sub/../../root/x", "x" * 300, "a//b", "con", "nul", "a/b/..\\..\\..",
            str(root / "sub"), str(outside / "x"), str(root), str(root).upper(),
            str(root).replace("\\", "/") + "/sub", "\\\\?\\" + str(root / "x")]
    roots = [str(root), str(root) + "\\", str(root).replace("\\", "/"), str(root / "sub" / ".."),
             str(base / "nonexistent"), str(root).lower(), str(root / "jout")]
    for r in roots:
        for rel in rels:
            for ab in (False, True):
                yield {"op": "inside", "root": r, "rel": rel, "absolute_ok": ab}

    # zips: members, extraction
    n = 0

    def scratch():
        nonlocal n
        n += 1
        return str(base / "x" / f"r{n}")

    for name, p in zf.items():
        if not name.endswith(".zip"):
            continue
        yield {"op": "zip_members", "zip": str(p)}
        d = scratch()
        yield {"op": "unzip_inside", "dir": d, "zip": str(p), "dest": d + "\\out"}
        for suffix in ("dinput8.dll", "DINPUT8.DLL", ".fx", "d.fx", ".dll", "missing.dll", "/",
                       "", "y.txt", "\u015fey.fx", "one.bin", "b.fx"):
            d = scratch()
            yield {"op": "extract_one", "dir": d, "zip": str(p), "suffix": suffix,
                   "dest": d + "\\deep\\er\\dinput8.dll"}
        for inner, dest_dir, ext, names in (
                ("Shaders", "reshade-shaders\\Shaders", None, None),
                ("Shaders/", "Shaders", [".fx"], None),
                ("/shaders/", "", [".fxh", ".FX"], None),
                ("Shaders", "S", None, ["a.fx", "B.fxh"]),
                ("Shaders", "S", [], []),
                ("Textures", "reshade-shaders/Textures", None, None),
                ("", "root", None, None),
                ("Shaders/sub", "deep", None, None),
                ("nope", "x", None, None)):
            d = scratch()
            yield {"op": "extract_tree", "dir": d, "zip": str(p), "inner": inner,
                   "dest_dir": dest_dir, "out_root": d + "\\game", "only_ext": ext,
                   "only_names": names}
    d = scratch()
    yield {"op": "extract_one", "dir": d, "zip": str(zf["normal.zip"]), "suffix": "a.fx",
           "dest": d + "\\file\\x.fx", "setup": [{"path": "file", "text": "a file"}]}
    yield {"op": "unzip_inside", "dir": d, "zip": str(base / "nozip.zip"), "dest": d + "\\o"}
    # open(dest, "wb") refuses a hidden or system file (CREATE_ALWAYS), and
    # pathlib's mkdir(parents=True) names the piece that failed, not the leaf
    for setup_, dest in (
            ([{"path": "deep/er/dinput8.dll", "text": "old", "attrs": 2}], "deep\\er\\dinput8.dll"),
            ([{"path": "deep/er/dinput8.dll", "text": "old", "attrs": 4}], "deep\\er\\dinput8.dll"),
            ([{"path": "deep/er/dinput8.dll", "dir": True}], "deep\\er\\dinput8.dll"),
            ([{"path": "file", "text": "a file"}], "file\\deeper\\x.fx"),
            ([{"path": "a/file", "text": "a file"}], "a\\file\\b\\c\\x.fx")):
        d = scratch()
        yield {"op": "extract_one", "dir": d, "zip": str(zf["normal.zip"]), "suffix": "a.fx",
               "dest": d + "\\" + dest, "setup": setup_, "want_filename": True}
    for setup_, dest_dir in (([{"path": "game/S/a.fx", "text": "old", "attrs": 2}], "S"),
                             ([{"path": "game/S/B.FXH", "text": "old", "attrs": 4}], "S"),
                             ([{"path": "game/S", "text": "a file"}], "S"),
                             ([{"path": "game", "text": "a file"}], "S\\x")):
        d = scratch()
        yield {"op": "extract_tree", "dir": d, "zip": str(zf["normal.zip"]), "inner": "Shaders",
               "dest_dir": dest_dir, "out_root": d + "\\game", "only_ext": None,
               "only_names": None, "setup": setup_, "want_filename": True}
    yield {"op": "extract_tree", "dir": d, "zip": str(zf["normal.zip"]), "inner": "Shaders",
           "dest_dir": "x", "out_root": str(root / "jout"), "only_ext": None, "only_names": None}

    # refuse_links
    clean = base / "clean"
    (clean / "a" / "b").mkdir(parents=True, exist_ok=True)
    (clean / "a" / "f.txt").write_text("x")
    yield {"op": "refuse_links", "root": str(clean)}
    yield {"op": "refuse_links", "root": str(base / "missing")}
    yield {"op": "refuse_links", "root": str(root)}
    lk = base / "links"
    (lk / "z" / "y").mkdir(parents=True, exist_ok=True)
    (lk / "first.txt").write_text("x")
    _junction(lk / "z" / "y" / "j", outside)
    yield {"op": "refuse_links", "root": str(lk)}
    try:
        os.symlink(outside / "nofile", lk / "z" / "filelink")
    except OSError:
        pass
    yield {"op": "refuse_links", "root": str(lk)}
    yield {"op": "refuse_links", "root": str(lk / "z" / "y")}

    yield from download_requests(base, zf, scratch)
    yield from fetch_requests(base, scratch)


def _ok(body="", hx=None, status=200, cl=True, **kw):
    s = {"status": status, **kw}
    if hx is not None:
        s["hex"] = hx
        size = len(bytes.fromhex(hx))
    else:
        s["body"] = body
        size = len(body.encode("utf-8"))
    if cl is True:
        s.setdefault("headers", {})["Content-Length"] = str(size)
    elif cl is not None and cl is not False:
        s.setdefault("headers", {})["Content-Length"] = str(cl)
    return s


def _x(e):
    return {"exc": e}


def download_requests(base, zf, scratch):
    U = "https://github.com/o/r/releases/download/v1/pkg.zip"
    good = zf["normal.zip"].read_bytes().hex()
    html = "<html>blocked by your provider</html>"
    cut = E("ConnectionResetError", "closed", winerror=10054)
    scen = [
        ("pkg.zip", {U: _ok(hx=good)}, {}),
        ("pkg.zip", {U: _ok(hx=good, cl=False)}, {}),
        ("pkg.zip", {U: _ok(hx=good, cl="")}, {}),
        ("pkg.zip", {U: _ok(html)}, {}),
        ("pkg.zip", {U: _ok(hx=good, cl=999)}, {}),
        ("pkg.zip", {U: _ok(hx=good, cl="abc")}, {}),
        ("pkg.zip", {U: _ok(hx=good, cl="-5")}, {}),
        ("pkg.zip", {U: [_ok(hx=good[:400], read_exc=cut, cl=len(good) // 2),
                         _ok(hx=good[400:], status=206)]}, {}),
        ("pkg.zip", {U: [_ok(hx=good[:400], read_exc=cut, cl=len(good) // 2),
                         _ok(hx=good, status=200)]}, {}),
        ("pkg.zip", {U: [_x(E("HTTPError", "Service Unavailable", code=503)), _ok(hx=good)]}, {}),
        ("pkg.zip", {U: _x(E("HTTPError", "Service Unavailable", code=503))}, {}),
        ("pkg.zip", {U: _x(E("HTTPError", "Bad Gateway", code=502))}, {"attempts": 1}),
        ("pkg.zip", {U: _x(E("HTTPError", "Not Found", code=404))}, {}),
        ("pkg.zip", {U: _x(E("HTTPError", "Forbidden", code=403))}, {}),
        ("pkg.zip", {}, {}),
        ("pkg.zip", {U: _x(E("URLError", reason=E("SSLCertVerificationError", CERT_TEXTS[0])))}, {}),
        ("pkg.zip", {U: _x(E("URLError", reason=E("SSLCertVerificationError", CERT_TEXTS[2])))}, {}),
        ("pkg.zip", {U: _x(E("URLError", reason=E("PermissionError", "denied", winerror=10013)))}, {}),
        ("pkg.zip", {U: _x(E("URLError", reason=E("gaierror", "getaddrinfo failed", errno=11001)))}, {}),
        ("pkg.zip", {U: _ok(hx=good[:200], read_exc=E("SSLError", EXCS[11]["msg"]))}, {}),
        ("pkg.zip", {U: _ok(hx=good[:200], read_exc=EXCS[10])}, {}),
        ("pkg.zip", {U: _ok(hx=good[:200], read_exc=E("SSLCertVerificationError", CERT_TEXTS[4]))}, {}),
        ("pkg.zip", {U: [_ok(hx=good[:200], read_exc=E("SSLError", "bad mac")), _ok(hx=good)]}, {}),
        ("pkg.zip", {U: _ok(hx=good[:200], read_exc=E("OSError", "No space left on device", errno=28))}, {}),
        ("pkg.zip", {U: _ok(hx=good[:200], read_exc=E("OSError", "full", winerror=112))}, {}),
        ("pkg.zip", {U: _ok(hx=good[:200], read_exc=E("TimeoutError", "timed out"))}, {}),
        ("pkg.zip", {U: _ok(hx=good[:200], read_exc=E("IncompleteRead", partial=100, expected=50))}, {}),
        ("pkg.zip", {U: _ok(hx=good[:200], read_exc=E("ValueError", "odd"))}, {}),
        ("pkg.zip", {U: _ok(hx=good)}, {"attempts": 0}),
        ("pkg.zip", {U: _ok(hx=good)}, {"attempts": -2}),
        ("pkg.zip", {U: _ok(hx=good)}, {"progress": False}),
        ("sub\\pkg.zip", {U: _ok(hx=good)}, {}),
        ("..\\escape.zip", {U: _ok(hx=good)}, {}),
        ("file", {U: _ok(html)}, {}),
        ("x.exe", {U: _ok("MZ\x00\x01")}, {}),
        ("x.DLL", {U: _ok(html)}, {}),
        ("x.7z", {U: _ok(hx="377abcaf271c0004")}, {}),
        ("x.addon64", {U: _ok("")}, {}),
        ("x.txt", {U: _ok("", cl=False)}, {}),
        ("x.zip.part", {U: _ok(html)}, {}),
        ("", {U: _ok(html)}, {}),
        (".zip", {U: _ok(html)}, {}),
        ("a.", {U: _ok(html)}, {}),
    ]
    for name, table, kw in scen:
        for url in (U,):
            d = scratch()
            yield {"op": "download", "dir": d, "url": url, "name": name, "net": table, **kw}
    # the cache already holds something
    for content, force in (("good", False), ("good", True), ("html", False), ("", False)):
        d = scratch()
        setup = [{"path": "cache/pkg.zip", "hex": good if content == "good" else
                  content.encode().hex()}]
        yield {"op": "download", "dir": d, "url": U, "name": "pkg.zip", "net": {U: _ok(hx=good)},
               "force": force, "setup": setup}
    d = scratch()
    yield {"op": "download", "dir": d, "url": U, "name": "pkg.zip",
           "net": {U: [_x(cut), _ok(hx=good[200:], status=206)]},
           "setup": [{"path": "cache/pkg.zip.part", "hex": good[:200]}]}
    d = scratch()
    yield {"op": "download", "dir": d, "url": U, "name": "pkg.zip", "net": {U: _ok(hx=good)},
           "setup": [{"path": "cache", "text": "a file where the cache folder goes"}]}
    # a hidden or system file left behind: open(tmp, "wb") is refused,
    # "ab" (a resume) is not; a stale dest is unlinked whatever its attrs
    for attrs in (2, 4):
        for net_ in ({U: _ok(hx=good)}, {U: [_x(cut), _ok(hx=good[200:], status=206)]}):
            d = scratch()
            yield {"op": "download", "dir": d, "url": U, "name": "pkg.zip", "net": net_,
                   "setup": [{"path": "cache/pkg.zip.part", "hex": good[:200], "attrs": attrs}],
                   "want_filename": True}
        d = scratch()
        yield {"op": "download", "dir": d, "url": U, "name": "pkg.zip", "net": {U: _ok(hx=good)},
               "setup": [{"path": "cache/pkg.zip", "text": "html", "attrs": attrs}],
               "want_filename": True}
    d = scratch()
    yield {"op": "download", "dir": d, "url": U, "name": "sub\\deeper\\pkg.zip",
           "net": {U: _ok(hx=good)}, "setup": [{"path": "cache/sub", "text": "a file"}],
           "want_filename": True}
    for url in ("nourl", "x:a/b", "  https://github.com/o/r/pkg.zip  ", "https://h/p.zip#frag",
                "<URL:https://github.com/o/r/a.zip>", "HTTPS://github.com/a.zip"):
        for spec in (_x(E("HTTPError", "Service Unavailable", code=503)), _ok(html),
                     _x(E("URLError", reason=E("TimeoutError", "timed out")))):
            d = scratch()
            yield {"op": "download", "dir": d, "url": url, "name": "p.zip",
                   "net": {url.strip().strip("<>").replace("URL:", ""): spec}, "default": spec}
    d = scratch()
    yield {"op": "cache_size", "dir": d, "setup": [{"path": "cache/a", "text": "12345"},
                                                    {"path": "cache/s/b", "text": "123"},
                                                    {"path": "cache/e", "dir": True}]}
    yield {"op": "cache_size", "dir": scratch()}
    d = scratch()
    yield {"op": "clear_cache", "dir": d, "setup": [{"path": "cache/a", "text": "1"},
                                                     {"path": "other", "text": "2"}]}
    yield {"op": "cache_dir", "dir": scratch()}
    yield {"op": "cache_dir", "dir": d, "setup": [{"path": "cache", "text": "file"}]}


def fetch_requests(base, scratch):
    A = "https://api.github.com/repos/o/r/releases/latest"
    G = "https://github.com/o/r/raw/x.json"
    body = json.dumps({"tag_name": "v1", "assets": []})
    s503 = _x(E("HTTPError", "Service Unavailable", code=503))
    tables = [
        {A: _ok(body)},
        {A: s503},
        {A: [s503, s503, _ok(body)]},
        {A: [s503, s503, s503, _ok(body)]},
        {A: _x(E("HTTPError", "rate limit exceeded", code=403))},
        {A: _x(E("HTTPError", "Too Many Requests", code=429))},
        {A: _x(E("HTTPError", "Not Found", code=404))},
        {A: _x(E("HTTPError", "Unauthorized", code=401))},
        {A: _x(E("HTTPError", "Gone", code=410))},
        {A: _x(E("HTTPError", "Teapot", code=418))},
        {A: _x(E("URLError", reason=E("SSLCertVerificationError", CERT_TEXTS[0])))},
        {A: _x(E("URLError", reason=E("PermissionError", "no", winerror=10013)))},
        {A: _x(E("URLError", reason="plain reason"))},
        {A: _ok(body[:5], read_exc=E("TimeoutError", "timed out"))},
        {A: _ok(body[:5], read_exc=E("URLError", reason="mid-read"))},
        {A: _ok(body[:5], read_exc=E("IncompleteRead", partial=5, expected=10))},
        {A: _ok("<html>not json</html>")},
        {A: _ok("")},
        {A: _ok(hx="ff fe 00".replace(" ", ""))},
        {A: _ok("\ufeff" + body)},
        {A: _ok("[1, 2,]")},
        {A: _ok('{"a": "\\ud83d\\ude00", "b": [true, false, null, 1.5e3, -0, 12345678901234]}')},
        {A: _ok('  {"dup": 1, "dup": 2}  ')},
    ]
    for t in tables:
        for url in (A, G):
            t2 = {url: v for v in t.values()}
            yield {"op": "fetch_text", "dir": scratch(), "url": url, "net": t2}
            yield {"op": "json_get", "dir": scratch(), "url": url, "net": t2}
    for url in ("nourl", "x:y", "https:"):
        yield {"op": "fetch_text", "dir": scratch(), "url": url, "net": {},
               "default": _x(E("URLError", reason=E("SSLCertVerificationError", CERT_TEXTS[6])))}
        yield {"op": "fetch_text", "dir": scratch(), "url": url, "net": {}, "default": s503}
    # json_get falling back to github.com's pages
    page = ('<a href="/o/r/releases/download/v2/a.zip">x</a>'
            '<a href="/o/r/releases/download/v2/b%20c.dll">y</a>')
    hp = {"https://github.com/o/r/releases/latest": {"status": 200,
                                                      "url": "https://github.com/o/r/releases/tag/v2"},
          "https://github.com/o/r/releases/expanded_assets/v2": _ok(page)}
    for api in (_x(E("HTTPError", "rate limit", code=403)), s503, _ok("garbage"),
                _x(E("HTTPError", "Not Found", code=404)),
                _x(E("URLError", reason=E("SSLCertVerificationError", CERT_TEXTS[0])))):
        yield {"op": "json_get", "dir": scratch(), "url": A, "net": {A: api, **hp}}
        yield {"op": "json_get", "dir": scratch(), "url": A, "net": {A: api}}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
# The Python twin of the port's fixes, applied in the diff only:
#   net-host  url.split("/")[2] is the whole URL when there is no third piece
#   net-gz    a .gz is checked for its magic and decoded to its end
#   net-lower extract_tree's tail starts after the characters whose lower
#             case is the key (U+0130 grows one character when lowered)
import contextlib  # noqa: E402
import gzip  # noqa: E402


class _L(list):
    def __init__(self, it, url):
        super().__init__(it)
        self._url = url

    def __getitem__(self, i):
        if isinstance(i, int) and i == 2 and len(self) <= 2:
            return self._url
        return super().__getitem__(i)


class _U(str):
    """A URL whose split("/") answers [2] with the URL itself (net-host)."""
    def split(self, sep=None, maxsplit=-1):
        parts = str.split(self, sep, maxsplit)
        return _L(parts, str(self)) if sep == "/" else parts


_LR = net._looks_right
_ET = net.extract_tree


def _lr_fixed(path, suffix):
    if suffix.lower() != ".gz":
        return _LR(path, suffix)
    try:
        with open(path, "rb") as f:
            if not f.read(8).startswith(b"\x1f\x8b"):
                return False
    except OSError:
        return False
    try:
        with gzip.open(path) as g:
            while g.read(1 << 20):
                pass
        return True
    except (OSError, EOFError, zlib.error):
        return False


def _after_lowered(s, n):
    got = 0
    for i, c in enumerate(s):
        if got == n:
            return s[i:]
        got += len(c.lower())
        if got > n:
            return None
    return "" if got == n else None


def _et_fixed(zpath, inner_dir, dest_dir, out_root, only_ext=None, only_names=None):
    written = []
    key = inner_dir.strip("/").lower()
    with zipfile.ZipFile(zpath) as z:
        for n in z.namelist():
            if n.endswith("/"):
                continue
            parts = n.split("/")
            rel = "/".join(parts[1:]) if len(parts) > 1 else n
            if not rel.lower().startswith(key + "/"):
                continue
            tail = _after_lowered(rel, len(key) + 1)
            if tail is None or "/" in tail:
                continue
            if only_ext and not tail.lower().endswith(only_ext):
                continue
            if only_names and tail.lower() not in tuple(x.lower() for x in only_names):
                continue
            try:
                target = net.inside(Path(out_root) / dest_dir, tail)
            except net.OutsideError:
                continue
            target.parent.mkdir(parents=True, exist_ok=True)
            with z.open(n) as src, open(target, "wb") as out:
                shutil.copyfileobj(src, out, 1 << 20)
            written.append(Path(out_root) / dest_dir / tail)
    return written


@contextlib.contextmanager
def twin():
    """core/net with the port's fixes (also used by rustdiff/sources)."""
    net._looks_right, net.extract_tree = _lr_fixed, _et_fixed
    try:
        yield
    finally:
        net._looks_right, net.extract_tree = _LR, _ET


def with_u(req):
    return dict(req, url=_U(req["url"])) if isinstance(req.get("url"), str) else req


_IDS = {"looks_right": "net-gz", "extract_tree": "net-lower"}


def py_fixed(req):
    op = req.get("op")
    if op not in ("looks_right", "extract_tree", "download", "fetch_text", "json_get"):
        return None
    with twin():
        ans = py_answer(with_u(req))
    fid = _IDS.get(op) or ("net-gz" if str(req.get("name", "")).lower().endswith(".gz") else "net-host")
    return {"id": fid, "ans": ans}


def _gz_fixtures(base):
    d = base / "fixgz"
    d.mkdir(parents=True, exist_ok=True)
    full = gzip.compress(b"tar body " * 4000)
    (d / "full.tar.gz").write_bytes(full)
    (d / "cut.tar.gz").write_bytes(full[:len(full) // 2])
    (d / "html.tar.gz").write_bytes(b"<html>blocked</html>")
    z = d / "dotted.zip"
    with zipfile.ZipFile(z, "w") as zf:
        zf.writestr("root/\u0130x/a.fx", b"fx")
    return d, full


def FIXED(base):
    d, full = _gz_fixtures(base)
    out = [
        {"id": "net-gz", "req": {"op": "looks_right", "path": str(d / "cut.tar.gz"), "suffix": ".gz"},
         "py": {"ok": True}, "rs": {"ok": False}},
        {"id": "net-gz", "req": {"op": "looks_right", "path": str(d / "html.tar.gz"), "suffix": ".gz"},
         "py": {"ok": True}, "rs": {"ok": False}},
    ]
    # an honest archive still passes on both sides
    assert py_answer({"op": "looks_right", "path": str(d / "full.tar.gz"), "suffix": ".gz"}) == {"ok": True}
    g = str(d / "g")
    req = {"op": "extract_tree", "dir": g, "zip": str(d / "dotted.zip"), "inner": "\u0130x",
           "dest_dir": "S", "out_root": g + "\\game", "only_ext": None, "only_names": None}
    a = py_answer(req)
    tw = py_fixed(req)["ans"]
    assert a["ok"] == [g + "\\game\\S\\.fx"], a
    assert tw["ok"] == [g + "\\game\\S\\a.fx"], tw
    out.append({"id": "net-lower", "req": req, "py": a, "rs": tw})
    # a cut .gz download is refused, not cached (no Content-Length sent)
    U = "https://github.com/doitsujin/dxvk/releases/download/v2.5/dxvk-2.5.tar.gz"
    h = str(d / "h")
    dl = {"op": "download", "dir": h, "url": U, "name": "dxvk-2.5.tar.gz",
          "net": {U: _ok(hx=full[:len(full) // 2].hex(), cl=False)}}
    a, tw = py_answer(dl), py_fixed(dl)["ans"]
    assert "ok" in a and tw.get("err") == "WrongContent", (a, tw)
    out.append({"id": "net-gz", "req": dl, "py": a, "rs": tw})
    return out
