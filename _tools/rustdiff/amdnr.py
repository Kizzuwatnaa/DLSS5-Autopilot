r"""core/amdnr.py against the port: the release asset, the layout a game
gets, the refusals, the two ini edits, the model-pack difference and what
dlssnr-amd.log says. The real package's ini files and OptiScaler.ini are
read from the cache when a package was unpacked there.
"""
from __future__ import annotations

import itertools
import struct
from pathlib import Path

from core import amdnr, net


def py_answer(req: dict):
    op = req["op"]
    try:
        if op == "consts":
            a = amdnr
            return {"ok": {
                "ROUTE": a.ROUTE, "REPO": a.REPO, "LIST_API": a.LIST_API, "SKIP": list(a.SKIP),
                "DIR": a.DIR, "INI": a.INI, "LOG": a.LOG, "CRASH": a.CRASH,
                "ADDON64": a.ADDON64, "ADDON32": a.ADDON32, "ASI": a.ASI, "PROBE": a.PROBE,
                "HAND_RECORD": a.HAND_RECORD, "HAND_BACKUP": a.HAND_BACKUP,
                "SUB_OPTI": a.SUB_OPTI, "SUB_RESHADE": a.SUB_RESHADE, "OPTI_PLUGIN": a.OPTI_PLUGIN,
                "OPTI_KEYS": [list(x) for x in a.OPTI_KEYS],
                "MODEL_SHA": [list(x) for x in a.MODEL_SHA.items()],
                "EXTRACTOR": a.EXTRACTOR, "INT4_TOOL": a.INT4_TOOL, "TOOL_SECONDS": a.TOOL_SECONDS,
                "UNPACK": list(a.UNPACK), "DLSSNR_PICKS": list(a.DLSSNR_PICKS),
                "NETS": [a.SMALL, a.SILVER, a.SMALL_OPT, a.SILVER_OPT],
            }}
        if op == "asset_bits":
            return {"ok": amdnr.asset_bits(req["name"])}
        if op == "pick_asset":
            r = amdnr.pick_asset(req["rels"], req["bits"])
            return {"ok": list(r) if r else None}
        if op == "sub_route":
            return {"ok": amdnr.sub_route(req["api"], req["bits"], req["native"], req["upscaler"])}
        if op == "why_not":
            return {"ok": amdnr.why_not(req["api"], req["bits"])}
        if op == "start_model":
            return {"ok": amdnr.start_model({n: None for n in req["names"]})}
        if op == "ini_edit":
            return {"ok": amdnr.ini_edit(req["raw"], req["sub"], req["model"])}
        if op == "opti_ini":
            return {"ok": amdnr.opti_ini(req["raw"])}
        if op == "read_log":
            return {"ok": amdnr.read_log(req["text"])}
        if op == "dlssnr_entry":
            return {"ok": amdnr.dlssnr_entry(req["entries"], req["want"])}
        if op == "refusal":
            return {"ok": amdnr.refusal(req["api"], req["bits"], req["native"], req["upscaler"],
                                        Path(req["root"]), req["card"], req["arch"], req["ignore"])}
        if op == "delta":
            return {"ok": amdnr.delta(bytes.fromhex(req["base"]), bytes.fromhex(req["diff"])).hex()}
    except Exception as e:
        return {"err": type(e).__name__}
    return {"err": f"unknown op {op}"}


NAMES = [
    "DLSSNR-AMD-Vulkan-Windows-0.1.1m1-preview-x86_64.zip",
    "DLSSNR-AMD-Vulkan-Windows-0.1.1m1-preview-i686.zip",
    "dlssnr-amd-vulkan-windows-0.2.0-preview-X86_64.ZIP",
    "DLSSNR-AMD-Vulkan-Windows-launcher-0.1.1m1-preview-x86_64.zip",
    "DLSSNR-AMD-Vulkan-Windows-0.1.1m1-launcher--preview-x86_64.zip",
    "RedOtter-DLSSNR-AMD-Vulkan-Windows-0.1-preview-x86_64.zip",
    "DLSSNR-AMD-Vulkan-Windows-0.1-lang-CJK-preview-x86_64.zip",
    "DLSSNR-AMD-Vulkan-Windows-0.1.1m1-preview-x86_64.zip\n",
    "DLSSNR-AMD-Vulkan-Windows-0.1.1m1-preview-x86_64.zip\n\n",
    "DLSSNR-AMD-Vulkan-Windows--preview-x86_64.zip",
    "DLSSNR-AMD-Vulkan-Windows-0.1 m1-preview-x86_64.zip",
    "DLSSNR-AMD-Vulkan-Windows-0.1\u00e9-preview-x86_64.zip",
    "DLSSNR-AMD-Vulkan-Windows-0.1.1m1-preview-arm64.zip",
    "DLSSNR-AMD-Vulkan-Windows-0.1.1m1-preview-x86_64.7z",
    "xDLSSNR-AMD-Vulkan-Windows-0.1-preview-x86_64.zip", "", "DLSSNR-AMD-Linux-0.1-preview-x86_64.zip",
]

APIS = [None, "", "DX9", "dx9", "DX10", "DX11", "dx11", "DX12", "Vulkan", "VULKAN", "OpenGL", "DX8", "x"]


def _rels():
    def asset(name, url="https://x/" + "a", dig="sha256:ABCDEF"):
        return {"name": name, "browser_download_url": url, "digest": dig}
    good64 = NAMES[0]
    good32 = NAMES[1]
    yield []
    yield None
    yield {"a": 1}
    yield [{"tag_name": "v1", "published_at": "2026-12-01", "assets": [asset(good64), asset(good32)]}]
    yield [{"tag_name": "v1", "published_at": "2026-12-01", "assets": [asset(good64)]},
           {"tag_name": "v2", "published_at": "2026-12-08", "assets": [asset(good64, dig="")]}]
    yield [{"tag_name": "v2", "published_at": "2026-12-08", "draft": True, "assets": [asset(good64)]},
           {"tag_name": "v1", "published_at": "2026-12-01", "assets": [asset(NAMES[3]), asset(good64, dig="md5:x")]}]
    yield [{"tag_name": None, "published_at": None, "assets": [asset(good64, url="")]},
           {"published_at": 5, "assets": [5, "x", asset(good32)]},
           {"tag_name": "same", "published_at": "2026", "assets": [asset(good64)]},
           {"tag_name": "same2", "published_at": "2026", "assets": [asset(good64)]}]
    yield [{"tag_name": "t", "assets": {"a": 1}}, {"tag_name": "u", "assets": "abc"},
           {"tag_name": "v", "assets": None}, {"tag_name": "w", "assets": [asset(good64, dig="SHA256:AbC")]}]
    yield [{"tag_name": "t", "assets": 7}]
    yield [{"tag_name": "t", "published_at": {"x": 1}, "assets": [asset(good64)]},
           {"tag_name": "u", "published_at": [1], "assets": [asset(good64)]}]


INIS = [
    "[Network]\nModel = CC_SILVER_AARDWOLD\n[RenoDX]\nEnabled = 0\n",
    "[Network]\r\nModel = X\r\n\r\n[RenoDX]\r\nEnabled = 0\r\nEnabled = 0\r\n",
    "[RenoDX]\nEnabled = 1\n[Network]\nModel = X\n",
    "[Network]\nModel=X\n[RenoDX]\nEnabled = 0\n",
    "[Network] ; c\nModel = X\x0bEnabled = 0\n[RenoDX]\x1cEnabled = 0\u2028",
    "Model = X\n[RenoDX]\nEnabled = 0\n", "", "[]\nModel = X",
    " [Network]\nModel = X\n[RenoDX]\nEnabled = 0",
]

OPTIS = [
    "[Plugins]\nLoadAsiPlugins=false\n[Log]\nLogToFile=false\nLogLevel=2\n[Menu]\nFGShortcutKey=0x23\n",
    "[Plugins]\r\nLoadAsiPlugins = auto\r\nLoadAsiPlugins=x\r\n[Log]\r\n  LogToFile\t= auto\r\nLogLevel=2\r\n[Menu]\r\nFGShortcutKey=1\r\n",
    "[Plugins]\nLoadAsiPlugins=false\n[Log]\nLogToFile=false\n[Menu]\nFGShortcutKey=0\n",
    "LoadAsiPlugins=false\n[Plugins]\n[Log]\nLogLevel=1\nLogToFile=1\n[Menu]\nFGShortcutKey=0\n[Plugins]\nLoadAsiPlugins=1",
    "[Plugins]\r\nLoadAsiPlugins=false\n[Log]\nLogToFile=false\r\nLogLevel=2\r\n[Menu]\r\nFGShortcutKey=0",
    "\x1c[Plugins]\nLoadAsiPlugins=false\n[Log]\nLogToFile=0\nLogLevel=0\n[Menu]\nFGShortcutKey=0",
    "",
]

LOGS = [
    "", "[nr] ReShade add-on loaded from C:\\g (build 1)\n",
    "[nr] vulkan-1.dll is loaded from x\nNR on 1920x1080, network 960x544, 2 passes, 4.10 ms (network 3.00)\n",
    "DLSS5_Feed: Frames: 0 with NR, 10 without\n", "DLSS5_Feed: Frames: 00 with NR\nFrames: 12 with NR",
    "Frames: \u0663 with NR", "Frames: 99999999999999999999999 with NR",
    "OptiScaler plugin started\nNot running: the game has no 3D\nCannot run: x\n",
    "Cannot run: one\nCannot run: two  \n", "dlssnr-amd.asi\nNR on 1x1, network 1x1",
    "xNR on 1x1, network 1x1", "the add-on cannot run here: no Vulkan\n",
    "ACO Mode: off in this run, so\nthis GPU (RDNA3) runs NR as ACO's machine code only, and ACO Mode is off\n",
    "no dlssnr-amd folder in C:\\game\x1c\nNot running: y",
    "Not running: \u2003spaced\u2003", "Not running: \x1f",
    # the 0.1.1m1 binaries' own count lines (finding 1), hostile counts,
    # and a reason quoted inside / before / after the proof (finding 2)
    "[nr] last 10 s: 600 evaluations ran NR, 3 passed the frame through (passed: 3 x Cannot run: x); ok\n",
    "[nr] last 10 s: 0 evaluations ran NR, 9 passed the frame through (Cannot run: y); z\n",
    "Cannot run: early\n[nr] session: 12 evaluations ran NR, 0 passed the frame through\n",
    "[nr] session: 12 evaluations ran NR, 0 passed the frame through\nNot running: later\n",
    "[nr] session: 12 evaluations ran NR, 0 passed",
    "[nr] session: 99999999999999999999999 evaluations ran NR\n",
    "[nr] session: 000 evaluations ran NR\n[nr] session: \u0663 evaluations ran NR\n",
    "[nr] last \u0661 s: 5 evaluations ran NR\n",
    "[d3d12] last 10 s: 4 frames ran NR on the D3D12 passthrough, 0 recorded\n",
    "[nr] frames: 7 enhanced, 0 declined; 1.00 ms\n", "[nr] frames: 0 enhanced, 7 declined\n",
    "[nr] feature #1: frame reuse, last 30 frames: NR on 15, rebuilt 15\n",
    "[nr] wilsjo2 layer 0: frame reuse, last 30 frames: NR on 0, rebuilt 30\nCannot run: w\n",
    "\u00e9[nr] session: 3 evaluations ran NR\u00e9 Cannot run: \u00e9\n\u00e9Cannot run: after\u00e9",
]

ENTRIES = [
    [], None, "x",
    [{"label": "310.9.16"}, {"label": "310.8.0", "url": "u"}],
    [{"label": "310.9.16-nvidia", "url": "a"}, {"label": "310.8.0", "url": "b"}],
    [5, {"label": "310.8.0"}, {"tag": "310.9.16-nvidia"}],
    [{"label": "x", "tag": "310.9.16"}, {"label": None}],
]


def _pack(entries: list[tuple[str, int, int]], body: bytes = b"") -> bytes:
    out = b"NRMODEL1" + struct.pack("<I", len(entries)) + b"\0\0\0\0"
    for name, off, size in entries:
        nb = name.encode("utf8")
        out += struct.pack("<I", len(nb)) + nb + struct.pack("<QQ", off, size)
    return out + body


def _diff(entries: list[tuple[str, bytes]], extra: bytes = b"") -> bytes:
    out = b"NRXDIFF1" + struct.pack("<I", len(entries))
    for name, data in entries:
        nb = name.encode("utf8")
        out += struct.pack("<I", len(nb)) + nb + struct.pack("<Q", len(data)) + data
    return out + extra


def _deltas():
    hdr = len(_pack([("w0", 0, 4), ("w1", 0, 2)]))
    base = _pack([("w0", hdr, 4), ("w1", hdr + 4, 2)], b"\x01\x02\x03\x04\xaa\xbb")
    yield base, _diff([])
    yield base, _diff([("w0", b"\xff\x00\xff\x00")])
    yield base, _diff([("w0", b"\x01\x01\x01\x01"), ("w1", b"\x10\x20")])
    yield base, _diff([("opt/w0", b"\x00\x00\x00\x01")])
    yield base, _diff([("opt/w0", b"\x00\x00\x00\x01"), ("x/w1", b"\x01\x01"), ("w1", b"\x02\x02")])
    yield base, _diff([("opt/w0", b"\x00")])
    yield base, _diff([("nos", b"\x00")])
    yield base, _diff([("w0", b"\x00\x00")])
    yield base, _diff([("w0", b"\x00\x00\x00\x00")], b"\x00\x01")
    yield base, _diff([("w0", b"\x00\x00\x00\x00")])[:-2]
    yield base, b"NRXDIFF0"
    yield b"NRMODEL0", _diff([])
    yield b"", b""
    yield _pack([("w0", 9999, 4)], b"\x01\x02"), _diff([("w0", b"\x01\x02\x03\x04")])
    yield _pack([("w0", hdr - 18 + 4, 4)], b"\x01\x02"), _diff([("w0", b"\x01\x02\x03\x04")])
    yield _pack([("w0", 0, 4), ("w0", 0, 2)]), _diff([("w0", b"\x01\x02")])
    yield _pack([("\xff", 0, 1)]).replace(b"\xc3\xbf", b"\xff\xff", 1), _diff([])
    yield base, _diff([("\u00e9/w1", b"\x00\x01")])
    yield _pack([("w0", 2 ** 64 - 1, 1)]), _diff([("n/w0", b"\x01")])


def requests(base: Path, games: list[Path]):
    yield {"op": "consts"}
    for n in NAMES:
        yield {"op": "asset_bits", "name": n}
    for rels in _rels():
        for bits in (64, 32):
            yield {"op": "pick_asset", "rels": rels, "bits": bits}
    for api in APIS:
        for bits in (None, 32, 64, 16):
            yield {"op": "why_not", "api": api, "bits": bits}
            for native, ups in itertools.product((False, True), ("", "fsr", "xess")):
                yield {"op": "sub_route", "api": api, "bits": bits, "native": native, "upscaler": ups}
    for names in ([], ["CC_SMALL_FP8.bin"], ["CC_SILVER_AARDWOLD.bin"], ["x", "CC_SMALL_FP8.bin"]):
        yield {"op": "start_model", "names": names}
    inis, optis = list(INIS), list(OPTIS)
    try:
        pkg = next(p for p in (net.cache_dir() / "dlssnr-amd").glob("DLSSNR-AMD-*")
                   if (p / ".complete").is_file())
        for f in (pkg / "ini").glob("*.ini"):
            inis.append(f.read_text(encoding="utf-8-sig"))
        optis.append((pkg / "optiscaler/release/OptiScaler.ini").read_text(encoding="utf-8-sig"))
    except (StopIteration, OSError):
        pass
    for raw in inis:
        for sub in (amdnr.SUB_OPTI, amdnr.SUB_RESHADE, ""):
            for model in ("CC_SMALL_FP8", "CC_SILVER_AARDWOLD"):
                yield {"op": "ini_edit", "raw": raw, "sub": sub, "model": model}
    for raw in optis:
        yield {"op": "opti_ini", "raw": raw}
    for t in LOGS:
        yield {"op": "read_log", "text": t}
    for e in ENTRIES:
        for want in ("", "310.8.0", "310.9.16", "310.9.16-nvidia", "none"):
            yield {"op": "dlssnr_entry", "entries": e, "want": want}
    hand = base / "hand"
    hand.mkdir(parents=True, exist_ok=True)
    (hand / amdnr.HAND_RECORD).write_text("x")
    clean = base / "clean"
    clean.mkdir(parents=True, exist_ok=True)
    for root in (hand, clean):
        for card, arch in ((None, None), ("", None), ("AMD Radeon RX 9070 XT", "rdna4"),
                           ("AMD Radeon RX 580", "old"), ("AMD Radeon(TM) Graphics", None)):
            for ignore in (False, True):
                for api, bits, native, ups in (("DX11", 64, False, ""), ("DX12", 32, False, ""),
                                               ("Vulkan", 64, False, ""), ("Vulkan", 64, True, ""),
                                               ("DX9", 32, False, "")):
                    yield {"op": "refusal", "api": api, "bits": bits, "native": native, "upscaler": ups,
                           "root": str(root), "card": card, "arch": arch, "ignore": ignore}
    for b, d in _deltas():
        yield {"op": "delta", "base": b.hex(), "diff": d.hex()}
