r"""core/covers.py against the port: the art cache (keys, kinds, meta.json,
pending's clock arithmetic), choosing a picture by hand, Xbox manifests,
Epic's catalog cache (base64, json.loads of bytes) and manifests, the Steam
name match over every code point, the CDN URLs, and lookup() end to end on
a fake network with the log lines it writes.

covers.ROOT, EPIC_DATA and prefs.FILE point into each request's scratch
folder; urllib's urlopen is the fake from rustdiff.net; log.write is
captured. On this machine the real Epic data is read, never written, and
every game folder gets xbox(), key() and epic_manifest().
"""
from __future__ import annotations

import base64
import hashlib
import json
import os
import re
import stat
import types
import urllib.parse
import urllib.request
from pathlib import Path

from core import covers, prefs

from . import net as rnet
from .net import E, _ok, _x

_STAMP = re.compile(r'("(?:miss|when)": )[-0-9.e+a-zA-Z]+')
REAL_EPIC = covers.EPIC_DATA


def _listing(d: Path) -> list:
    out = []
    for root, _dirs, files in os.walk(d):
        for f in files:
            p = Path(root) / f
            rel = str(p.relative_to(d)).replace("\\", "/")
            b = p.read_bytes()
            c = (_STAMP.sub(r"\g<1>T", b.decode("utf8", "replace")) if rel.endswith("meta.json")
                 else hashlib.sha1(b).hexdigest()[:16])
            try:
                os.chmod(p, stat.S_IWRITE | stat.S_IREAD)
            except OSError:
                pass
            out.append([rel, c])
    return sorted(out)


def _ids(d: dict) -> list:
    return [[k, hashlib.sha1(json.dumps(v).encode()).hexdigest()] for k, v in d.items()]


def _game(req):
    g = req.get("game") or {}
    return types.SimpleNamespace(name=g.get("name", ""), folder=g.get("folder", ""), source=g.get("source", ""))


def _j(req, k):
    t = req.get(k)
    return json.loads(t) if isinstance(t, str) else None


def _call(op, req, g):
    if op == "online":
        return covers.online()
    if op == "undecided":
        return covers.undecided()
    if op == "key":
        return covers.key(req["folder"])
    if op == "norm_path_many":
        return [covers._norm_path(x) for x in req["names"]]
    if op == "norm_many":
        return [covers.norm(x) for x in req["names"]]
    if op == "strip_edition":
        return covers.strip_edition(req["n"])
    if op == "splitext":
        return list(os.path.splitext(req["p"]))
    if op == "image_ext":
        return covers.image_ext(bytes.fromhex(req["hex"]))
    if op in ("user", "got"):
        return [[k, str(p)] for k, p in getattr(covers, op)(g).items()]
    if op == "meta":
        return json.dumps(covers._meta(g))
    if op == "store":
        p = covers._store(g, req["prefix"], req["kind"], bytes.fromhex(req["hex"]))
        return None if p is None else str(p)
    if op == "pending":
        return covers.pending(g, req.get("now"))
    if op == "set_user":
        rd = req.get("readable")
        return covers.set_user(g, req["kind"], req["src"], None if rd is None else (lambda p: rd))
    if op == "reset_user":
        return covers.reset_user(g)
    if op == "xbox_file":
        p = covers._xbox_file(Path(req["folder"]), req["rel"])
        return None if p is None else str(p)
    if op == "xbox":
        return [[k, str(p)] for k, p in covers.xbox(req["folder"]).items()]
    if op == "parse_catcache":
        return _ids(covers.parse_catcache(bytes.fromhex(req["hex"])))
    if op == "catalog_items":
        return _ids(covers._catalog_items())
    if op == "catalog_twice":
        covers._catalog_items()
        return _ids(covers._catalog_items())
    if op == "epic_manifest":
        m = req.get("manifests")
        d = covers.epic_manifest(req["folder"], Path(m) if m else None)
        return None if d is None else json.dumps(d)
    if op == "epic_urls":
        cat = covers._catalog_items() if req.get("real_epic") else covers.parse_catcache(bytes.fromhex(req["hex"]))
        return [list(x) for x in covers.epic_urls(_j(req, "manifest"), cat).items()]
    if op == "match":
        a = covers.match(req["name"], _j(req, "items"))
        return None if a is None else str(a)
    if op == "steam_urls":
        return [list(x) for x in covers.steam_urls(_j(req, "appid"),
                                                   _j(req, "assets") if "assets" in req else None).items()]
    try:
        if op == "steam_assets":
            a = covers.steam_assets(_j(req, "appid"))
            return None if a is None else json.dumps(a)
        if op == "get":
            b = covers._get(req["url"], req["limit"])
            return None if b is None else b.hex()
        if op == "lookup":
            return covers.lookup(g, appid=_j(req, "appid"))
    except covers._SwitchedOff:
        return {"raised": "_SwitchedOff"}
    except covers._Offline as e:
        return {"raised": "_Offline", "msg": str(e)}
    raise AssertionError(op)


def py_answer(req: dict):
    d = rnet.setup(req)
    for it in req.get("setup", []):
        if it.get("ro"):
            os.chmod(d / it["path"], stat.S_IREAD)
    fake = rnet.FakeNet(req.get("net"), req.get("default"))
    lines: list = []
    saved = (urllib.request.urlopen, prefs.FILE, covers.ROOT, covers.EPIC_DATA, covers.log)
    urllib.request.urlopen = fake.urlopen
    prefs.FILE = d / "settings.json"
    prefs._good.clear()
    covers.ROOT = d / "art"
    covers.EPIC_DATA = REAL_EPIC if req.get("real_epic") else d / "epic"
    covers._catalog = None
    covers.log = types.SimpleNamespace(write=lambda t, level="info": lines.append(t))
    try:
        try:
            out = {"ok": _call(req["op"], req, _game(req))}
        except Exception as e:
            out = {"err": type(e).__name__}
    finally:
        (urllib.request.urlopen, prefs.FILE, covers.ROOT, covers.EPIC_DATA, covers.log) = saved
        prefs._good.clear()
        covers._catalog = None
    out["log"] = lines
    out["calls"] = fake.calls
    out["files"] = _listing(d)
    return out


# ----------------------------------------------------------------- fixtures

JPG = b"\xff\xd8\xff\xe0" + bytes(range(64))
PNG = b"\x89PNG\r\n\x1a\n" + bytes(range(40))
BMP = b"BM" + bytes(30)
HTML = b"<html>captive portal</html>"
ON = {"path": "settings.json", "text": '{"online_art": true}'}
OFF = {"path": "settings.json", "text": '{"online_art": false}'}


def t(path, data):
    if isinstance(data, bytes):
        return {"path": path, "hex": data.hex()}
    return {"path": path, "text": data}


def cat_b64(items) -> str:
    return base64.b64encode(json.dumps(items).encode()).decode()


def steam_items_url(aid) -> str:
    q = json.dumps({"ids": [{"appid": int(aid)}], "context": {"language": "english", "country_code": "US"},
                    "data_request": {"include_assets": True}}, separators=(",", ":"))
    return covers.STEAM_ITEMS.format(q=urllib.parse.quote(q))


def search_url(name) -> str:
    term = urllib.parse.quote(" ".join(str(name).translate(covers._SYMBOLS).split()))
    return covers.STEAM_SEARCH.format(term=term)


NAMES = [
    "Grand Theft Auto IV", "Grand Theft Auto IV: The Complete Edition", "GRAND THEFT AUTO IV the complete edition",
    "The Division", "The Division 2", "DEATH STRANDING 2: ON THE BEACH", "DEATH STRANDING 2", "Death Stranding",
    "Death Stranding Director's Cut", "Assassin\u2019s Creed\u00ae Unity", "Pok\u00e9mon\u2122 Legends",
    "Tom Clancy's Rainbow Six\u00ae Siege", "Ratchet & Clank", "Ratchet and Clank", "  spaced   out  ",
    "", "\u2122", "Stra\u00dfe", "\u0130stanbul", "\uff26\uff55\uff4c\uff4c\uff57\uff49\uff44\uff54\uff48",
    "Caf\u00e9", "Cafe\u0301", "\u00bd Life", "\u2460 circled", "\ufb01nal \ufb02ight", "Ki\u017f",
    "Dark Souls III: Deluxe Edition", "Fallout 4 Game of the Year Edition", "Fallout 4 GOTY",
    "Skyrim Special Edition", "Skyrim: Special Edition", "Half-Life 2: Episode One", "Elden Ring",
    "ELDEN RING Shadow of the Erdtree", "Hades II", "Witcher 3: Wild Hunt", "The Witcher 3: Wild Hunt",
    "X\u0000Y", "a\u200bb", "\u03a3\u03c3\u03c2 greek", "\u65e5\u672c\u8a9e", "\U0001d400\U0001d401 math",
    "R\u00e9sum\u00e9 & Co\u2019s", "edition", "the goty", "x goty", "x the goty", "Doom 2016\u00a0",
]


def _all_chars():
    return [chr(c) for c in range(0x110000) if not 0xD800 <= c < 0xE000]


def requests(base: Path, games: list[Path]):
    n = 0

    def d():
        nonlocal n
        n += 1
        return str(base / f"r{n}")

    gfolder = str(base / "games" / "Some Game")
    G = {"name": "Some Game", "folder": gfolder, "source": ""}
    K = covers.key(gfolder)
    A = f"art/{K}"

    # ---- settings
    for txt in ['{"online_art": true}', '{"online_art": false}', "{}", '{"online_art": 1}', '{"online_art": 0}',
                '{"online_art": 1.0}', '{"online_art": 0.0}', '{"online_art": "yes"}', '{"online_art": null}',
                '{"online_art": 2}', "{broken", "[1]", "\ufeff{}", None]:
        setup = [] if txt is None else [t("settings.json", txt)]
        for op in ("online", "undecided"):
            yield {"op": op, "dir": d(), "setup": setup}

    # ---- every code point through norm() and normcase()
    chars = _all_chars()
    for i in range(0, len(chars), 4000):
        chunk = chars[i:i + 4000]
        yield {"op": "norm_many", "dir": d(), "names": ["a" + c + "b" for c in chunk]}
        yield {"op": "norm_path_many", "dir": d(), "names": chunk}
    yield {"op": "norm_many", "dir": d(), "names": NAMES}
    yield {"op": "norm_path_many", "dir": d(), "names": [
        "C:/Games/X/", "c:\\games\\x\\\\", "D:\\\u0130stanbul\\\u01c4", "", "\\\\server\\share\\",
        "C:\\\u03a3\u039f\u03a3", "Z:/a/b/c", "\\\\?\\C:\\Long\\"] + [str(g) for g in games]}
    for f in ["C:/Games/X/", "c:\\games\\x", "D:\\\u0130stanbul\\\u01c4", "", "x", gfolder] + [str(g) for g in games]:
        yield {"op": "key", "dir": d(), "folder": f}
    for s in ["grand theft auto iv the complete edition", "x goty", "the goty", "goty", "x the goty edition",
              "a directors cut", "a  deluxe   edition", "a digital deluxe edition", "a edition", "",
              "dark souls iii deluxe edition", "x game of the year edition goty"]:
        yield {"op": "strip_edition", "dir": d(), "n": s}
    for p in ["a.jpg", ".jpg", "..jpg", "a..jpg", "a.", "a", "a.b.c", "...", "got-cover.JPG", "x\\.y", "x/.y.z"]:
        yield {"op": "splitext", "dir": d(), "p": p}
    for b in [JPG, PNG, BMP, b"BM" + bytes(24), b"BM" + bytes(25), HTML, b"", b"\xff\xd8", b"\x89PNG\r\n\x1a"]:
        yield {"op": "image_ext", "dir": d(), "hex": b.hex()}

    # ---- the cache folder
    many = [t(f"{A}/got-cover.jpg", JPG), t(f"{A}/got-cover.PNG", PNG), t(f"{A}/got-hero.bmp", BMP),
            t(f"{A}/got-logo.gif", JPG), t(f"{A}/got-other.jpg", JPG), t(f"{A}/user-cover.jpg", JPG),
            t(f"{A}/GOT-hero.jpg", JPG), t(f"{A}/got-cover..jpg", JPG), t(f"{A}/got-.jpg", JPG),
            t(f"{A}/.jpg", JPG), t(f"{A}/got-cover", JPG), {"path": f"{A}/got-logo.png", "dir": True},
            t(f"{A}/user-hero.Bmp", BMP)]
    for setup in ([], many, [t("art", "a file where the folder goes")]):
        for op in ("user", "got"):
            yield {"op": op, "dir": d(), "game": G, "setup": setup}

    metas = [None, '{"miss": 5}', "[1]", "{broken", "\ufeff{}", b"\xff\xfe{}", "[" * 5000, "[" * 50 + "]" * 50,
             '{"name": "\\u00e9", "a": [1.5, 1e400, -0.0, 12345678901234567890123]}', ""]
    for m in metas:
        setup = [] if m is None else [t(f"{A}/meta.json", m)]
        yield {"op": "meta", "dir": d(), "game": G, "setup": setup}

    # ---- _store
    for prefix in ("got-", "user-"):
        for settings in ([ON], [OFF], []):
            for data in (JPG, PNG, BMP, HTML, b"", b"BM" + bytes(10)):
                for kind in ("cover", "hero"):
                    yield {"op": "store", "dir": d(), "game": G, "prefix": prefix, "kind": kind,
                           "hex": data.hex(), "setup": settings}
    for extra in ([t(f"{A}/got-cover.png", PNG), t(f"{A}/got-cover.jpg", JPG)],
                  [t(f"{A}/got-cover.jpg", JPG)], [t(f"{A}/got-cover.bmp", BMP)],
                  [dict(t(f"{A}/got-cover.png", PNG), ro=True)],
                  [dict(t(f"{A}/got-cover.jpg", JPG), ro=True)],
                  [{"path": f"{A}/got-cover.jpg", "dir": True}],
                  [{"path": f"{A}/got-cover.part", "dir": True}],
                  [dict(t(f"{A}/got-cover.part", b"x"), ro=True)],
                  [t("art", "file")], [t(f"art/{K}", "file")]):
        for data in (JPG, PNG):
            yield {"op": "store", "dir": d(), "game": G, "prefix": "got-", "kind": "cover",
                   "hex": data.hex(), "setup": [ON] + extra}
    yield {"op": "store", "dir": d(), "game": G, "prefix": "got-", "kind": "cover",
           "hex": (JPG + bytes(8 * 1024 * 1024)).hex(), "setup": [ON]}

    # ---- pending
    now = 1_800_000_000.5
    meta_cases = [None, {"miss": now - 10, "name": "Some Game"}, {"miss": now - 10, "name": "Other"},
                  {"miss": now - 8 * 24 * 3600, "name": "Some Game"}, {"miss": now - 3600, "ttl": 60, "name": "Some Game"},
                  {"miss": now - 30, "ttl": 60.5, "name": "Some Game"}, {"miss": True, "name": "Some Game"},
                  {"miss": int(now), "name": "Some Game"}, {"miss": "x", "name": "Some Game"},
                  {"miss": now - 10, "ttl": "x", "name": "Some Game"}, {"miss": now - 10, "ttl": True, "name": "Some Game"},
                  {"miss": now - 10, "ttl": False, "name": "Some Game"}, {"miss": now - 10},
                  {"miss": now - 10, "ttl": 10 ** 30, "name": "Some Game"}, {"miss": now + 1e9, "name": "Some Game"}]
    raw_metas = ['{"miss": 1e400, "name": "Some Game"}', '{"miss": NaN, "name": "Some Game"}',
                 '{"miss": -Infinity, "name": "Some Game"}', '{"miss": %d, "name": "Some Game"}' % (10 ** 400),
                 '{"miss": 1800000000, "ttl": Infinity, "name": "Some Game"}', '{"miss": 1800000000, "ttl": NaN, "name": "Some Game"}',
                 '{"miss": 1800000000, "ttl": %d, "name": "Some Game"}' % (10 ** 400), "[" * 5000]
    for settings in ([ON], [OFF]):
        for m in meta_cases + raw_metas:
            setup = list(settings)
            if m is not None:
                setup.append(t(f"{A}/meta.json", m if isinstance(m, str) else json.dumps(m)))
            yield {"op": "pending", "dir": d(), "game": G, "now": now, "setup": setup}
    for extra in ([t(f"{A}/user-cover.png", PNG)], [t(f"{A}/got-cover.jpg", JPG)], [t(f"{A}/got-hero.jpg", JPG)]):
        yield {"op": "pending", "dir": d(), "game": G, "now": now, "setup": [ON] + extra}

    # ---- set_user / reset_user
    src = base / "src"
    srcs = {"jpg": t("src/a.jpg", JPG), "png": t("src/a.png", PNG), "html": t("src/a.html", HTML),
            "empty": t("src/e.jpg", b""), "big": t("src/big.jpg", JPG + bytes(8 * 1024 * 1024)),
            "exact": t("src/exact.jpg", JPG + bytes(8 * 1024 * 1024 - len(JPG))), "dir": {"path": "src/d.jpg", "dir": True}}
    for kind in ("cover", "hero", "logo", "banner", ""):
        for name, it in srcs.items():
            for rd in (None, True, False):
                dd = d()
                p = str(Path(dd) / it["path"])
                yield {"op": "set_user", "dir": dd, "game": G, "kind": kind, "src": p, "readable": rd, "setup": [it]}
    dd = d()
    yield {"op": "set_user", "dir": dd, "game": G, "kind": "cover", "src": str(Path(dd) / "missing.jpg")}
    dd = d()
    yield {"op": "set_user", "dir": dd, "game": G, "kind": "cover", "src": str(Path(dd) / "src/a.jpg"),
           "setup": [srcs["jpg"], t("art", "x")]}
    dd = d()
    yield {"op": "set_user", "dir": dd, "game": G, "kind": "cover", "src": str(Path(dd) / "src/a.jpg"),
           "readable": False, "setup": [srcs["jpg"], dict(t(f"{A}/user-cover.png", PNG), ro=True)]}
    yield {"op": "reset_user", "dir": d(), "game": G, "setup": many}
    yield {"op": "reset_user", "dir": d(), "game": G,
           "setup": [dict(t(f"{A}/user-cover.jpg", JPG), ro=True), t(f"{A}/user-hero.png", PNG)]}
    yield {"op": "reset_user", "dir": d(), "game": G}
    del src

    # ---- Xbox
    xb = []
    cfg1 = ('<Game>\r\n <ShellVisuals Square480x480Logo="Assets\\Big.png" Square150x150Logo="Assets/Mid.png"\r\n'
            '   StoreLogo = "StoreLogo.png" SplashScreenImage="Assets\\Splash.png" />\r\n</Game>')
    xb.append([t("MicrosoftGame.config", cfg1), t("Assets/Big.png", PNG), t("Assets/Splash.png", PNG)])
    xb.append([t("MicrosoftGame.config", cfg1), t("Assets/Big.scale-100.png", PNG),
               t("Assets/Big.scale-200.png", PNG + bytes(100)), t("Assets/big.SCALE-400.PNG", PNG + bytes(50)),
               t("Assets/Big.jpg", JPG), t("Assets/Bigger.scale-100.png", PNG + bytes(999)),
               t("Assets/Splash.targetsize-24.png", PNG)])
    xb.append([t("MicrosoftGame.config", cfg1), t("Assets/Mid.png", PNG), t("StoreLogo.scale-100.png", PNG)])
    xb.append([t("MicrosoftGame.config", '<x Square480x480Logo="..\\outside.png" StoreLogo="\\\\Assets\\\\a.png" '
                 'Image="C:\\Windows\\win.ini" SplashScreenImage=""/>'), t("Assets/a.png", PNG)])
    xb.append([t("MicrosoftGame.config", "<x nothing=\"here\"/>"),
               t("AppxManifest.xml", "<Package><Properties><Logo>  Assets\\Store.png \r\n</Logo></Properties>"
                 '<VisualElements SplashScreenImage="Splash.png" Square310x310Logo="Missing.png"/></Package>'),
               t("Assets/Store.png", PNG), t("Splash.png", PNG)])
    xb.append([t("appxmanifest.xml", "\ufeff<Logo>Logo.png</Logo><Logo>Other.png</Logo>"), t("Logo.png", PNG), t("Other.png", PNG)])
    xb.append([t("appxmanifest.xml", "<Logo>\x1cLogo.png\x85</Logo>"), t("Logo.png", PNG)])
    xb.append([t("appxmanifest.xml", "<Logo>\u3000Logo.png\u3000</Logo>"), t("Logo.png", PNG)])
    xb.append([t("MicrosoftGame.config", b"\xff\xfe" + '<x StoreLogo="a.png"/>'.encode("utf-16-le")), t("a.png", PNG)])
    xb.append([t("MicrosoftGame.config", b'<x StoreLogo="caf\xe9.png" Image="\xff.png"/>'), t("caf\ufffd.png", PNG)])
    xb.append([t("MicrosoftGame.config", '<x StoreLogo="a.png"/>' + " " * (2 * 1024 * 1024)), t("a.png", PNG),
               t("AppxManifest.xml", '<x Image="h.png"/>'), t("h.png", PNG)])
    xb.append([{"path": "MicrosoftGame.config", "dir": True}, t("appxmanifest.xml", '<x STORELOGO="s.png" storelogo="t.png"/>'),
               t("s.png", PNG), t("t.png", PNG)])
    xb.append([t("MicrosoftGame.config", '<x StoreLogo="Dir.png"/>'), {"path": "Dir.scale-100.png", "dir": True},
               t("Dir.scale-200.png", b"")])
    xb.append([t("MicrosoftGame.config", '<x StoreLogo="sub/x.png" Image="nodir/y.png"/>'), t("sub/x.scale-1.png", PNG)])
    xb.append([t("MicrosoftGame.config", '<x StoreLogo=".png" Image="noext"/>'), t(".png.scale-1", PNG), t("noext.a", PNG),
               t("noext.b", PNG + b"x")])
    xb.append([t("MicrosoftGame.config", '<x a="1" StoreLogo="a.png" b="2"/>\n<Logo></Logo>')])
    xb.append([])
    for i, setup in enumerate(xb):
        dd = d()
        yield {"op": "xbox", "dir": dd, "folder": dd, "setup": setup}
        yield {"op": "xbox", "dir": dd, "folder": dd.replace("\\", "/") + "/", "setup": setup}
    for rel in ["Assets\\Big.png", "Assets/Big.png", "\\Assets\\Big.png", "/Assets/Big.png", "", "..", "a\\..\\b",
                "...", "Assets\\Big", "Assets\\Nope.png", "D:x.png", "C:\\Windows\\win.ini", "Assets\\.\\Big.png",
                "Assets\\\\Big.png", "Assets\\Big.png\\", ".\\Assets"]:
        dd = d()
        yield {"op": "xbox_file", "dir": dd, "folder": dd, "rel": rel, "setup": xb[1]}
    for g in games:
        yield {"op": "xbox", "dir": d(), "folder": str(g)}
        yield {"op": "epic_manifest", "dir": d(), "folder": str(g), "real_epic": True}

    # ---- Epic catalog cache
    items = [{"id": "aaa", "namespace": "ns1", "keyImages": [
        {"type": "DieselGameBoxTall", "url": "https://cdn/tall.jpg"},
        {"type": "DieselGameBox", "url": "http://cdn/box.jpg"},
        {"type": "DieselGameBoxWide", "url": "https://cdn/wide.jpg"},
        {"type": "DieselGameBoxLogo", "url": 5}, "junk", None]},
        {"id": "main", "namespace": "ns2", "keyImages": [{"type": "OfferImageTall", "url": "https://cdn/offer.jpg"},
                                                         {"type": "DieselGameBoxLogo", "url": "https://cdn/logo.png"}]},
        {"id": "strk", "keyImages": "text"}, {"id": "numk", "keyImages": 5}, {"id": "dictk", "keyImages": {"a": 1}},
        {"id": "nonek", "keyImages": None}, {"id": "falsek", "keyImages": False}, {"id": "truek", "keyImages": True},
        {"id": "aaa", "namespace": "dupe", "keyImages": []}, {"id": 5}, {"noid": 1}, "str", 7,
        {"id": "\u00e9\u65e5", "keyImages": [{"type": "DieselGameBoxTall", "url": "https://x/\u00e9.jpg"}]},
        {"id": "big", "n": 12345678901234567890123456789, "f": 1e400}]
    raw = cat_b64(items)
    cats = {
        "ok": raw.encode(), "spaced": (" \r\n" + raw[:20] + "\n" + raw[20:] + " \t").encode(),
        "junk": ("!!" + raw[:8] + "*" + raw[8:]).encode(), "nopad": raw.rstrip("=").encode(),
        "extra_after_pad": (base64.b64encode(b"[1]").decode() + "AAAA").encode(),
        "one_extra": (raw.rstrip("=") + "A").encode() if len(raw.rstrip("=")) % 4 == 0 else (raw + "A").encode(),
        "notlist": base64.b64encode(b'{"id": "x"}'), "utf16": base64.b64encode(json.dumps(items[:2]).encode("utf-16")),
        "utf16le": base64.b64encode(json.dumps(items[:2]).encode("utf-16-le")),
        "utf16be": base64.b64encode(json.dumps(items[:2]).encode("utf-16-be")),
        "utf32": base64.b64encode(json.dumps(items[:2]).encode("utf-32")),
        "utf32le": base64.b64encode(json.dumps(items[:2]).encode("utf-32-le")),
        "bom": base64.b64encode(b"\xef\xbb\xbf" + json.dumps(items[:2]).encode()),
        "latin1": base64.b64encode('[{"id": "caf\u00e9"}]'.encode("latin-1")),
        "deep": base64.b64encode(b"[" * 5000), "empty": b"", "ws": b"  \n", "pad_only": b"====",
        "short_pad": b"QQ=", "pad_mid": b"QQ==QUJD", "pad_early": b"Q=Q=", "plain": b"[1,2]",
        "two": base64.b64encode(b"[]")[:2], "garbage": bytes(range(256)),
        "urlsafe": base64.urlsafe_b64encode(json.dumps([{"id": "\u00ff\u00fe>>?"}]).encode()),
    }
    for name, c in cats.items():
        yield {"op": "parse_catcache", "dir": d(), "hex": c.hex()}
    for name in ("ok", "deep", "empty", "garbage"):
        for op in ("catalog_items", "catalog_twice"):
            yield {"op": op, "dir": d(), "setup": [t("epic/Catalog/catcache.bin", cats[name])]}
    yield {"op": "catalog_items", "dir": d(), "setup": [{"path": "epic/Catalog/catcache.bin", "dir": True}]}
    yield {"op": "catalog_items", "dir": d()}
    yield {"op": "catalog_items", "dir": d(), "real_epic": True}

    # ---- Epic manifests
    gf = str(base / "games" / "EpicGame")
    mans = [t("m/a.item", json.dumps({"InstallLocation": "C:/Other", "CatalogItemId": "x"})),
            t("m/b.item", "{broken"), t("m/c.item", "[1]"), {"path": "m/d.item", "dir": True},
            t("m/e.item", json.dumps({"InstallLocation": 5})), t("m/f.item", json.dumps({"InstallLocation": ""})),
            t("m/g.ITEM", json.dumps({"InstallLocation": gf.upper().replace("\\", "/") + "/", "CatalogItemId": "aaa",
                                      "CatalogNamespace": "ns1"})),
            t("m/h.item", json.dumps({"InstallLocation": gf, "CatalogItemId": "second"})),
            t("m/i.txt", json.dumps({"InstallLocation": gf})), t("m/j.item", b"\xff\xfe\x00{"),
            t("m/k.item", "\ufeff" + json.dumps({"InstallLocation": gf}))]
    for folder in (gf, gf + "\\", gf.lower(), str(base / "games" / "Nope"), "5", "C:\\Other"):
        yield {"op": "epic_manifest", "dir": d(), "folder": folder, "manifests": None, "setup": [
            dict(m, path="epic/Manifests/" + m["path"][2:]) for m in mans]}
        dd = d()
        yield {"op": "epic_manifest", "dir": dd, "folder": folder, "manifests": str(Path(dd) / "m"), "setup": mans}
    dd = d()
    yield {"op": "epic_manifest", "dir": dd, "folder": gf, "manifests": str(Path(dd) / "m"),
           "setup": [t("m/z.item", "[" * 5000)] + mans}
    yield {"op": "epic_manifest", "dir": d(), "folder": gf, "manifests": None}

    manifests = [{"CatalogItemId": "aaa", "CatalogNamespace": "ns1"}, {"CatalogItemId": "aaa", "CatalogNamespace": "other"},
                 {"CatalogItemId": "aaa"}, {"CatalogItemId": "aaa", "MainGameCatalogItemId": "main"},
                 {"CatalogItemId": "nope", "MainGameCatalogItemId": "main", "MainGameCatalogNamespace": "ns2"},
                 {"CatalogItemId": "nope", "MainGameCatalogItemId": "main", "MainGameCatalogNamespace": "zz"},
                 {"CatalogItemId": "strk"}, {"CatalogItemId": "numk"}, {"CatalogItemId": "dictk"},
                 {"CatalogItemId": "nonek"}, {"CatalogItemId": "falsek"}, {"CatalogItemId": "truek"},
                 {"CatalogItemId": [1]}, {"CatalogItemId": {"a": 1}}, {"CatalogItemId": 5}, {"CatalogItemId": None},
                 {"CatalogItemId": ""}, {}, {"CatalogItemId": "\u00e9\u65e5", "CatalogNamespace": ""},
                 {"CatalogItemId": "aaa", "CatalogNamespace": 0}, [1], "x", None]
    for m in manifests:
        yield {"op": "epic_urls", "dir": d(), "manifest": json.dumps(m), "hex": cats["ok"].hex()}
    if REAL_EPIC.is_dir():
        for it in sorted((REAL_EPIC / "Manifests").glob("*.item")):
            yield {"op": "epic_urls", "dir": d(), "manifest": it.read_text(encoding="utf8", errors="replace"),
                   "real_epic": True}
            try:
                loc = json.loads(it.read_text(encoding="utf8")).get("InstallLocation", "")
            except ValueError:
                continue
            yield {"op": "epic_manifest", "dir": d(), "folder": str(loc), "real_epic": True}

    # ---- match
    store_items = [
        [{"type": "app", "id": 12210, "name": "Grand Theft Auto IV: The Complete Edition"}],
        [{"type": "app", "id": 1, "name": "Grand Theft Auto IV"}, {"type": "app", "id": 2, "name": "GTA IV"}],
        [{"id": "3280350", "name": "DEATH STRANDING 2: ON THE BEACH"}, {"id": 5, "name": "DEATH STRANDING 2: Soundtrack"}],
        [{"id": 7, "name": "DEATH STRANDING 2: ON THE BEACH"}, {"id": 8, "name": "DEATH STRANDING 2: Another"}],
        [{"type": "dlc", "id": 9, "name": "Death Stranding"}, {"type": "app", "id": 10, "name": "Death Stranding"}],
        [{"id": 11, "name": "The Division 2"}], [{"id": 0, "name": "Elden Ring"}, {"id": -1, "name": "Elden Ring"}],
        [{"id": 1.9, "name": "Elden Ring"}], [{"id": True, "name": "Elden Ring"}], [{"id": " 42 ", "name": "Elden Ring"}],
        [{"id": "4_2", "name": "Elden Ring"}], [{"id": "\u0664\u0662", "name": "Elden Ring"}], [{"id": "x", "name": "Elden Ring"}],
        [{"id": None, "name": "Elden Ring"}, {"id": [1], "name": "Elden Ring"}, {"id": 3, "name": "Elden Ring"}],
        [{"id": "1e3", "name": "Elden Ring"}], [{"id": 12345678901234567890123456789, "name": "Elden Ring"}],
        [{"id": 4, "name": None}, {"id": 5, "name": 0}, {"id": 6, "name": 7}, {"id": 8, "name": ["Elden Ring"]}],
        [{"id": 9, "name": "Skyrim Special Edition"}, {"id": 10, "name": "Fallout 4 GOTY"}],
        [{"id": 12, "name": "Fallout 4: Game of the Year Edition"}],
        [{"id": 13, "name": "Fallout 4 Season Pass Edition"}], [{"id": 14, "name": "Hades II: Soundtrack"}],
        [{"id": 15, "name": "Half-Life 2: Episode One"}], [{"id": 16, "name": "Witcher 3: Wild Hunt GOTY"}],
        [{"id": 17, "name": "Ratchet and Clank"}], [{"id": 18, "name": "Ratchet & Clank"}],
        [{"id": 19, "name": "Stra\u00dfe"}], [{"id": 20, "name": "strasse"}], [{"id": 21, "name": "ELDEN RING: Shadow of the Erdtree"}],
        "text", 5, None, {"a": 1}, [], [1, "x", None], True, [{"type": None, "id": 1, "name": "Elden Ring"}],
        [{"type": "App", "id": 1, "name": "Elden Ring"}],
    ]
    for nm in NAMES:
        for items_ in store_items:
            yield {"op": "match", "dir": d(), "name": nm, "items": json.dumps(items_)}
    for raw_items in ('[{"id": 1e400, "name": "Elden Ring"}]', '[{"id": NaN, "name": "Elden Ring"}]',
                      '[{"id": -Infinity, "name": "x"}]', '[{"id": "%s", "name": "Elden Ring"}]' % ("9" * 5000), "5.5"):
        yield {"op": "match", "dir": d(), "name": "Elden Ring", "items": raw_items}

    # ---- steam_urls
    good_assets = {"asset_url_format": "steam/apps/3280350/${FILENAME}?t=1", "library_capsule": "abc/x.jpg",
                   "library_capsule_2x": "9b52" + "0" * 36 + "/library_capsule_2x.jpg",
                   "library_hero": "library_hero.jpg\n", "library_logo": "bad name.png"}
    for appid in ("3280350", "12210", '"3280350"', '" 7 "', "1.5", "true", '"x"', "null", "[1]", "1e400", "NaN"):
        for assets in (None, good_assets, {}, {"asset_url_format": "steam/apps/999/${FILENAME}"},
                       {"asset_url_format": "steam/apps/3280350/${FILENAME}/${FILENAME}", "library_hero": "h.png"},
                       {"asset_url_format": 5}, {"asset_url_format": "steam/apps/3280350/${FILENAME}", "library_hero": 5,
                                                 "library_logo": "a.PNG", "library_capsule": "a.jpg\n\n"},
                       [1], "x", 0, False):
            r = {"op": "steam_urls", "dir": d(), "appid": appid}
            if assets is not None:
                r["assets"] = json.dumps(assets)
            yield r

    # ---- the network: _get and steam_assets
    U = "https://example.test/pic.jpg"
    resps = [_ok(hx=JPG.hex()), _ok(hx=JPG.hex(), cl=10 ** 9), _ok(hx=JPG.hex(), cl="abc"), _ok(hx=JPG.hex(), cl=" 5 "),
             _ok(hx=JPG.hex(), cl=""), _ok(hx=JPG.hex(), cl=False), _ok(hx=(JPG * 2).hex(), cl=False),
             _ok(hx=JPG.hex(), cl="-1"), _ok(hx=JPG.hex(), cl="\u0665"),
             _x(E("HTTPError", "Not Found", code=404)), _x(E("HTTPError", "Service Unavailable", code=503)),
             _x(E("HTTPError", "Forbidden", code=403)), _x(E("HTTPError", "Too Many", code=429)),
             _x(E("HTTPError", "Gone", code=410)), _x(E("HTTPError", "Timeout", code=408)),
             _x(E("URLError", reason=E("gaierror", "getaddrinfo failed", errno=11001))),
             _x(E("TimeoutError", "timed out")), _x(E("ConnectionResetError", "reset", errno=104)),
             dict(_ok(hx=JPG.hex(), cl=False), read_exc=E("TimeoutError", "read timed out")),
             dict(_ok(body="", cl=False), read_exc=E("ConnectionResetError", "x" * 300))]
    for settings in ([ON], [OFF]):
        for r in resps:
            for limit in (len(JPG), len(JPG) - 1, 2 * 1024 * 1024):
                yield {"op": "get", "dir": d(), "url": U, "limit": limit, "net": {U: r}, "setup": settings}
    yield {"op": "get", "dir": d(), "url": "not a url", "limit": 5, "setup": [ON]}
    for body in ('{"response": {"store_items": [{"assets": %s}]}}' % json.dumps(good_assets),
                 '{"response": {"store_items": [{"assets": [1]}]}}', '{"response": {"store_items": []}}',
                 '{"response": {"store_items": {"a": 1}}}', '{"response": {"store_items": "abc"}}',
                 '{"response": {"store_items": 5}}', '{"response": {"store_items": [5]}}', '{"response": {}}',
                 '{"response": []}', "[]", "5", "{broken", "", '{"response": {"store_items": [{"x": 1}]}}',
                 '{"response": {"store_items": true}}', '{"response": "abc"}', "[" * 5000):
        for appid in ("3280350", '"77"'):
            u = steam_items_url(json.loads(appid))
            yield {"op": "steam_assets", "dir": d(), "appid": appid, "net": {u: _ok(body)}, "setup": [ON]}
    for r in resps[9:]:
        yield {"op": "steam_assets", "dir": d(), "appid": "5", "net": {steam_items_url(5): r}, "setup": [ON]}
    for appid in ('"x"', "[1]", "1e400", "null"):
        yield {"op": "steam_assets", "dir": d(), "appid": appid, "setup": [ON]}
    yield {"op": "steam_assets", "dir": d(), "appid": "5", "setup": [OFF]}
    yield {"op": "steam_assets", "dir": d(), "appid": "5", "net": {steam_items_url(5): _ok(hx="ff" * 4)}, "setup": [ON]}

    # ---- lookup end to end
    yield from lookup_requests(base, d, G, A, good_assets, cats)


def lookup_requests(base, d, G, A, good_assets, cats):
    def img_urls(aid, assets=None):
        return covers.steam_urls(aid, assets)

    def search(name, items):
        return {search_url(name): _ok(json.dumps({"items": items}))}

    elden = [{"type": "app", "id": 1245620, "name": "ELDEN RING"}]
    GE = dict(G, name="Elden Ring")
    u = img_urls(1245620)
    nets = [
        {},                                                      # every request fails to connect
        search("Elden Ring", elden),                             # matched, every picture missing (default exc)
        {**search("Elden Ring", elden), steam_items_url(1245620): _ok('{"response": {"store_items": []}}'),
         u["cover"][0]: _x(E("HTTPError", "Not Found", code=404)), u["cover"][1]: _ok(hx=JPG.hex()),
         u["hero"][0]: _ok(hx=PNG.hex()), u["hero"][1]: _ok(hx=PNG.hex()),
         u["logo"][0]: _x(E("HTTPError", "Not Found", code=404)), u["logo"][1]: _x(E("HTTPError", "Not Found", code=404))},
        {**search("Elden Ring", elden), steam_items_url(1245620): _ok('{"response": {"store_items": []}}'),
         u["cover"][0]: _ok(HTML.decode()), u["cover"][1]: _ok(""), u["cover"][2]: _x(E("HTTPError", "Not Found", code=404)),
         u["hero"][0]: _ok(hx=PNG.hex()), u["logo"][0]: _x(E("HTTPError", "Unavailable", code=503))},
        {**search("Elden Ring", elden), steam_items_url(1245620): _ok('{"response": {"store_items": []}}'),
         u["cover"][0]: _ok(hx=JPG.hex()), u["hero"][0]: _x(E("TimeoutError", "timed out " * 30))},
        search("Elden Ring", [{"id": 1, "name": "Elden Ring 2"}]),
        {search_url("Elden Ring"): _ok("{broken")},
        {search_url("Elden Ring"): _ok('{"items": 5}')},
        {search_url("Elden Ring"): _ok('{"items": [{"id": 1e400, "name": "x"}]}')},
        {search_url("Elden Ring"): _ok('[1]')},
        {search_url("Elden Ring"): _x(E("HTTPError", "Not Found", code=404))},
        {search_url("Elden Ring"): _x(E("HTTPError", "Forbidden", code=403))},
    ]
    for net in nets:
        for setup in ([ON], [OFF], [ON, t(f"art/{covers.key(G['folder'])}/meta.json",
                                              json.dumps({"miss": 4e9, "name": "Elden Ring"}))],
                      [ON, t(f"art/{covers.key(G['folder'])}/got-hero.jpg", JPG)]):
            yield {"op": "lookup", "dir": d(), "game": GE, "net": net, "setup": setup}
    # appid given by the caller
    for appid in ("1245620", '"1245620"', "0", '"x"', "[1]", "1.5", "null"):
        yield {"op": "lookup", "dir": d(), "game": GE, "appid": appid, "net": nets[2], "setup": [ON]}
    # names that never search
    for nm in ("", "\u2122", "   "):
        yield {"op": "lookup", "dir": d(), "game": dict(G, name=nm), "setup": [ON]}
    # with a store asset list
    ua = img_urls(1245620, good_assets)
    yield {"op": "lookup", "dir": d(), "game": GE, "setup": [ON], "net": {
        **search("Elden Ring", elden),
        steam_items_url(1245620): _ok(json.dumps({"response": {"store_items": [{"assets": dict(
            good_assets, asset_url_format="steam/apps/1245620/${FILENAME}")}]}})),
        **{x: _ok(hx=JPG.hex()) for x in ua["cover"][:1]}}}
    # Epic
    gf = str(base / "games" / "EpicGame")
    GEP = {"name": "Epic Game", "folder": gf, "source": "Epic"}
    man = t("epic/Manifests/a.item", json.dumps({"InstallLocation": gf, "CatalogItemId": "aaa",
                                                  "CatalogNamespace": "ns1", "MainGameCatalogItemId": "main"}))
    catf = t("epic/Catalog/catcache.bin", cats["ok"])
    epic_nets = [
        {"https://cdn/tall.jpg": _ok(hx=JPG.hex()), "https://cdn/wide.jpg": _ok(hx=PNG.hex()),
         "https://cdn/logo.png": _ok(hx=PNG.hex())},
        {"https://cdn/tall.jpg": _x(E("HTTPError", "Not Found", code=404)), "https://cdn/wide.jpg": _ok(hx=PNG.hex()),
         **search("Epic Game", [{"id": 99, "name": "Epic Game"}])},
        {"https://cdn/tall.jpg": _x(E("HTTPError", "Unavailable", code=503))},
    ]
    for net in epic_nets:
        for setup in ([ON, man, catf], [ON, man], [ON, catf], [ON, man, t("epic/Catalog/catcache.bin", cats["deep"])],
                      [ON, t("epic/Manifests/a.item", json.dumps({"InstallLocation": gf, "CatalogItemId": [1]})), catf],
                      [ON, t("epic/Manifests/a.item", "[" * 5000), catf]):
            for src in ("Epic", "epic", "EPIC", "steam"):
                yield {"op": "lookup", "dir": d(), "game": dict(GEP, source=src), "net": net, "setup": setup}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
# core/covers with the port's fixes, applied in the diff only.
import contextlib  # noqa: E402
import math  # noqa: E402

_ORIG = {n: getattr(covers, n) for n in ("_meta", "parse_catcache", "epic_manifest", "pending",
                                        "match", "_xbox_file")}


def _meta_fixed(game):
    try:
        return _ORIG["_meta"](game)
    except RecursionError:                                       # covers-deep
        return {}


def _catcache_fixed(raw):
    try:
        return _ORIG["parse_catcache"](raw)
    except RecursionError:                                       # covers-deep
        return {}


def _epic_manifest_fixed(folder, manifests=None):
    want = covers._norm_path(folder)
    man = manifests or (covers.EPIC_DATA / "Manifests")
    try:
        items = list(man.glob("*.item"))
    except OSError:
        return None
    for it in items:
        try:
            d = json.loads(it.read_text(encoding="utf8", errors="replace"))
        except (OSError, ValueError, RecursionError):            # covers-deep
            continue
        if isinstance(d, dict) and d.get("InstallLocation") and covers._norm_path(d["InstallLocation"]) == want:
            return d
    return None


def _pending_fixed(game, now=None):
    m = covers._meta(game)
    miss = m.get("miss")
    if isinstance(miss, int) and not isinstance(miss, bool):
        try:
            float(miss)
        except OverflowError:                                    # covers-overflow
            saved = covers._meta
            covers._meta = lambda g: {k: v for k, v in m.items() if k != "miss"}
            try:
                return _ORIG["pending"](game, now)
            finally:
                covers._meta = saved
    return _ORIG["pending"](game, now)


def _match_fixed(name, items):
    if isinstance(items, list):                                  # covers-overflow
        items = [it for it in items if not (isinstance(it, dict) and isinstance(it.get("id"), float)
                                            and math.isinf(it["id"]))]
    return _ORIG["match"](name, items)


def _xbox_file_fixed(folder, rel):
    r = rel.replace("/", "\\").lstrip("\\")
    if r[1:2] == ":":                                            # covers-drive
        return None
    return _ORIG["_xbox_file"](folder, rel)


_GROUPS = {"covers-deep": {"_meta": _meta_fixed, "parse_catcache": _catcache_fixed,
                           "epic_manifest": _epic_manifest_fixed},
           "covers-overflow": {"pending": _pending_fixed, "match": _match_fixed},
           "covers-drive": {"_xbox_file": _xbox_file_fixed}}


@contextlib.contextmanager
def _twin(groups):
    try:
        for g in groups:
            for n, f in _GROUPS[g].items():
                setattr(covers, n, f)
        yield
    finally:
        for n, f in _ORIG.items():
            setattr(covers, n, f)


def py_fixed(req):
    with _twin(_GROUPS):
        ans = py_answer(req)
    for g in _GROUPS:            # the finding that alone gives the answer
        with _twin([g]):
            if py_answer(req) == ans:
                return {"id": g, "ans": ans}
    return {"id": "covers-deep+overflow", "ans": ans}


def FIXED(base):
    """Proofs: the bug's value and the fix's value literal; the rest of the
    answer (log, calls, listing) is core/'s own for the same question."""
    out = []
    fx = base / "fx"
    win = os.path.join(os.environ.get("SystemRoot", "C:" + os.sep + "Windows"), "win.ini")
    q = {"op": "xbox_file", "dir": str(fx / "x"), "folder": str(fx / "x"), "rel": win, "setup": []}
    a = py_answer(q)
    if os.path.isfile(win):
        assert a.get("ok") == win, a
        out.append({"id": "covers-drive", "req": q, "py": a, "rs": dict(a, ok=None)})
    G = {"name": "Some Game", "folder": str(fx / "g")}
    deep = {"path": "art/" + covers.key(G["folder"]) + "/meta.json", "text": "[" * 5000 + "]" * 5000}
    q = {"op": "meta", "dir": str(fx / "m"), "game": G, "setup": [deep]}
    a = py_answer(q)
    assert a.get("err") == "RecursionError", a
    rs = {k: v for k, v in a.items() if k != "err"}
    rs["ok"] = "{}"
    out.append({"id": "covers-deep", "req": q, "py": a, "rs": rs})
    big = {"path": "art/" + covers.key(G["folder"]) + "/meta.json",
           "text": '{"miss": 1' + "0" * 400 + ', "name": "Some Game"}'}
    on = {"path": "settings.json", "text": '{"online_art": true}'}
    q = {"op": "pending", "dir": str(fx / "p"), "game": G, "setup": [on, big]}
    a = py_answer(q)
    assert a.get("err") == "OverflowError", a
    rs = {k: v for k, v in a.items() if k != "err"}
    rs["ok"] = True
    out.append({"id": "covers-overflow", "req": q, "py": a, "rs": rs})
    return out
