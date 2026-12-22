r"""core/gpu.py against the port.

Decisions are diffed exhaustively: card names from every NVIDIA generation
(desktop, laptop, Max-Q, workstation, data centre), AMD/Intel/virtual
adapters, odd spacing, casing and Unicode digits, every pair of a set of
them as an adapter list; driver version strings; recorded display-class
registries fed through a stand-in winreg; fatbin blobs that walk every
bounds check, plus the real nvngx_dlssnr.dll builds on this machine.
Detection itself (registry, nvapi64.dll, display config) is asked live,
read-only.
"""
from __future__ import annotations

import itertools
import os
import shutil
import struct
import sys
from pathlib import Path

from core import gpu

from . import touch

NAMES = [
    # pre-Turing GeForce
    "NVIDIA GeForce 8800 GTX", "NVIDIA GeForce 9800 GT", "NVIDIA GeForce GTX 260",
    "NVIDIA GeForce GTX 480", "NVIDIA GeForce GTX 580", "NVIDIA GeForce GTX 680",
    "NVIDIA GeForce GTX 780 Ti", "NVIDIA GeForce GTX 970", "NVIDIA GeForce GTX 980M",
    "NVIDIA GeForce GTX 1050 Ti", "NVIDIA GeForce GTX 1060 6GB", "NVIDIA GeForce GTX 1070",
    "NVIDIA GeForce GTX 1080 Ti", "NVIDIA GeForce GTX 1080 with Max-Q Design",
    "NVIDIA TITAN Xp", "NVIDIA TITAN V", "NVIDIA GeForce GT 1030", "NVIDIA GeForce GT 730",
    "NVIDIA GeForce MX150", "NVIDIA GeForce MX250", "NVIDIA GeForce MX330", "NVIDIA GeForce MX350",
    # Turing without tensor cores
    "NVIDIA GeForce GTX 1630", "NVIDIA GeForce GTX 1650", "NVIDIA GeForce GTX 1650 SUPER",
    "NVIDIA GeForce GTX 1650 Ti", "NVIDIA GeForce GTX 1650 Ti with Max-Q Design",
    "NVIDIA GeForce GTX 1660", "NVIDIA GeForce GTX 1660 Ti", "NVIDIA GeForce GTX 1660 SUPER",
    "NVIDIA GeForce GTX 1660Ti", "NVIDIA GeForce GTX1650", "GeForce GTX 1650 Mobile",
    "NVIDIA GeForce MX450", "NVIDIA GeForce MX 450", "NVIDIA GeForce MX550", "NVIDIA GeForce MX570",
    "NVIDIA T400", "NVIDIA T400 4GB", "NVIDIA T500", "NVIDIA T550 Laptop GPU", "NVIDIA T600",
    "NVIDIA T600 Laptop GPU", "NVIDIA T1000", "NVIDIA T1000 8GB", "NVIDIA T1200 Laptop GPU",
    "NVIDIA T2000", "Quadro T1000", "NVIDIA Quadro T1000", "NVIDIA Quadro T2000 with Max-Q Design",
    "NVIDIA T4000", "NVIDIA  T600", "NVIDIA\tT600", "QUADRO T1000X", "NVIDIA T6000",
    # Turing with tensor cores
    "NVIDIA GeForce RTX 2060", "NVIDIA GeForce RTX 2060 SUPER", "NVIDIA GeForce RTX 2070 SUPER",
    "NVIDIA GeForce RTX 2080 Ti", "NVIDIA GeForce RTX 2080 with Max-Q Design",
    "NVIDIA TITAN RTX", "Quadro RTX 4000", "NVIDIA Quadro RTX 5000", "NVIDIA Quadro RTX 8000",
    "NVIDIA Tesla T4",
    # Ampere
    "NVIDIA GeForce RTX 3050", "NVIDIA GeForce RTX 3050 Laptop GPU", "NVIDIA GeForce RTX 3060 Ti",
    "NVIDIA GeForce RTX 3060 Laptop GPU", "NVIDIA GeForce RTX 3070", "NVIDIA GeForce RTX 3080 Ti Laptop GPU",
    "NVIDIA GeForce RTX 3090", "NVIDIA GeForce RTX 3090 Ti", "NVIDIA RTX A2000", "NVIDIA RTX A2000 12GB",
    "NVIDIA RTX A4000", "NVIDIA RTX A6000", "NVIDIA RTX A500 Laptop GPU", "NVIDIA RTX A1000 6GB Laptop GPU",
    "NVIDIA A100-SXM4-80GB", "NVIDIA A10", "NVIDIA A40",
    # Ada
    "NVIDIA GeForce RTX 4050 Laptop GPU", "NVIDIA GeForce RTX 4060", "NVIDIA GeForce RTX 4060 Ti",
    "NVIDIA GeForce RTX 4070 SUPER", "NVIDIA GeForce RTX 4070 Ti SUPER", "NVIDIA GeForce RTX 4080",
    "NVIDIA GeForce RTX 4090", "NVIDIA GeForce RTX 4090 D", "NVIDIA GeForce RTX 4090D",
    "NVIDIA RTX 2000 Ada Generation", "NVIDIA RTX 4000 SFF Ada Generation", "NVIDIA RTX 5000 Ada Generation",
    "NVIDIA RTX 6000 Ada Generation", "NVIDIA L4", "NVIDIA L40S", "NVIDIA RTX 3500 Ada Generation Laptop GPU",
    # Hopper / Blackwell
    "NVIDIA H100 PCIe", "NVIDIA GeForce RTX 5050", "NVIDIA GeForce RTX 5060", "NVIDIA GeForce RTX 5060 Ti",
    "NVIDIA GeForce RTX 5070 Ti", "NVIDIA GeForce RTX 5080", "NVIDIA GeForce RTX 5090",
    "NVIDIA GeForce RTX 5090 Laptop GPU", "NVIDIA RTX PRO 6000 Blackwell Workstation Edition",
    "NVIDIA RTX PRO 4000 Blackwell", "NVIDIA B200", "NVIDIA Jetson AGX Orin",
    "NVIDIA Quadro P2000", "NVIDIA Quadro M4000", "NVIDIA Quadro K620", "NVIDIA Tesla V100-PCIE-16GB",
    # casing, spacing, odd numbers
    "nvidia geforce rtx 4070", "NVIDIA GEFORCE RTX4090", "rtx  4090", "GeForce RTX 4080",
    "RTX 3080", "GTX 1080", "RTX 50900", "GTX 16500", "RTX 999", "RTX 9999", "GTX 100",
    "RTX A10000", "RTX A12345", "RTXA2000", "RTX\tA4000", "RTX A123", "RTX A12", "RTX A2000x",
    "RTX A2000_", "RTX ADA", "ADAPTER RTX", "NVIDIA RTX ADA_", "NVIDIA RTX 4000 Ada\u0301",
    "NVIDIA RTX 4000 ADA\u00e9", "NVIDIA RTX 4000 \u00e9ADA", "NVIDIA RTX 4000 1ADA", "QUADRO RTX", "TITAN RTX 2000",
    "NVIDIA GTX\x1c1660", "NVIDIA GTX\u00a01660", "NVIDIA GTX\u20281660", "NVIDIA GTX 1660_",
    "NVIDIA GTX 1660\u00e9", "NVIDIA GTX 16602", "XGTX 1660", "_GTX 1660", "\u00e9GTX 1660", "EMX450",
    "NVIDIA MX4501", "NVIDIA MX\u00a0550", "NVIDIA MX 350", "NVIDIAT600", "NVIDIA T6001", "QUADRO\x1fT400",
    "NVIDIA RTX \u0664\u0660\u0669\u0660", "NVIDIA GTX 16\u0665\u0660", "NVIDIA RTX \uff14\uff10\uff19\uff10",
    "\uff2e\uff36\uff29\uff24\uff29\uff21 \uff32\uff34\uff38 4090", "NVIDIA RTX 4\u00b2", "NVIDIA RTX 40\u00b2\u00b3",
    "NVIDIA RTX \U0001d7d2\U0001d7d0\U0001d7d7\U0001d7d0", "stra\u00dfe NVIDIA RTX 3070", "NVIDIA RTX \u0131 3070",
    "NVIDIA GeForce RTX 4060 Ti_", "NVIDIA", "nvidia", "GEFORCE", "RTX", "QUADRO", "GeForce",
    "NVIDIA GeForce", "NVIDIA RTX", "GeForce RTX 30", "GTX 1660 RTX 2060", "RTX 2060 GTX 1660",
    "NVIDIA RTX A2000 Ada", "NVIDIA RTX 5000 Blackwell Ada", "Quadro RTX A4000", "TITAN RTX Blackwell",
    # other vendors and virtual adapters
    "Microsoft Basic Display Adapter", "AMD Radeon RX 7900 XTX", "AMD Radeon(TM) Graphics",
    "Radeon RX 580 Series", "Advanced Micro Devices, Inc.", "AMD FirePro W5100", "AMDRadeon",
    "Intel(R) UHD Graphics 770", "Intel(R) Arc(TM) A770 Graphics", "Intel(R) Iris(R) Xe Graphics",
    "Arc A750", "INTEL HD GRAPHICS 4000", "Parsec Virtual Display Adapter", "Meta Virtual Monitor",
    "Virtual Display Driver", "Citrix Indirect Display Adapter", "", " ", "\u00a0",
    "x" * 5000 + "RTX 4090", "RTX 4090 " + "y" * 5000,
]

# a subset for adapter lists: every pair and the triples with an iGPU
PAIR_POOL = [
    "NVIDIA GeForce RTX 4060 Ti", "NVIDIA GeForce RTX 2060", "NVIDIA GeForce GTX 1660",
    "NVIDIA GeForce GTX 1650", "NVIDIA GeForce GTX 1080 Ti", "NVIDIA GeForce MX450",
    "NVIDIA T600", "NVIDIA Quadro T1000", "Quadro T1000", "NVIDIA RTX A2000",
    "NVIDIA RTX 2000 Ada Generation", "NVIDIA GeForce RTX 5090", "NVIDIA A100-SXM4-80GB",
    "NVIDIA GeForce RTX 3060 Laptop GPU", "NVIDIA TITAN RTX", "NVIDIA GeForce GT 730",
    "AMD Radeon(TM) Graphics", "AMD Radeon RX 7900 XTX", "Intel(R) UHD Graphics 770",
    "Intel(R) Arc(TM) A770 Graphics", "Microsoft Basic Display Adapter", "Arc A750",
    "GeForce RTX 4080", "NVIDIA GeForce GTX 1660 Ti", "",
]
AMD_NAMES = [
    "AMD Radeon RX 9070 XT", "AMD Radeon RX 9070", "AMD Radeon RX 9060 XT",
    "AMD Radeon AI PRO R9700", "AMD Radeon RX 7900 XTX", "AMD Radeon RX 7600",
    "AMD Radeon PRO W7900", "AMD Radeon 780M Graphics", "AMD Radeon(TM) 780M",
    "AMD Radeon 890M", "AMD Radeon(TM) 8060S Graphics", "AMD Radeon 8050S",
    "AMD Radeon RX 6800 XT", "AMD Radeon RX 5700", "Radeon RX 580 Series",
    "AMD Radeon RX 480", "Radeon RX Vega", "AMD Radeon R9 290", "AMD Radeon R7 250",
    "AMD Radeon PRO W6800", "AMD Radeon 680M", "AMD Radeon 610M", "AMD Radeon HD 7970",
    "AMD Radeon(TM) Graphics", "Advanced Micro Devices RX9070", "amd radeon rx 9070 xt",
    "AMD Radeon RX\x1c9070", "AMD Radeon RX\u00a07900", "AMD Radeon RX 90700",
    "AMD Radeon RX 7900\u00e9", "AMD FirePro W5100", "AMD Instinct MI300X",
    "ATI Radeon HD 5870", "AMD RadeonRX 9070", "Radeon\u0130 RX 9070",
]

IGPUS = ["AMD Radeon(TM) Graphics", "Intel(R) UHD Graphics 770", "Microsoft Basic Display Adapter"]

ODD_NAMES = [None, 0, 0.0, False, "", [], {}, 5, 1.5, True, ["NVIDIA RTX 4090"], {"a": 1}]
SMS = [None, -1, 0, 50, 61, 70, 74, 75, 76, 80, 85, 86, 87, 88, 89, 90, 100, 101, 119, 120, 121, 200,
       75.0, 89.0, True, False, "75", "x", "", [75], {}]

DRIVERS = [
    "32.0.16.1692", "32.0.15.6094", "31.0.15.5222", "31.0.15.8180", "30.0.14.7141", "27.21.14.5671",
    "32.0.16.0", "32.0.16.10", "32.0.16.100", "32.0.1.1000", "32.0.6.1000", "1.2.3.4", "", ".", "...",
    "32.0..1692", "32.0.16.", "32.0.16.1692.1", "616.92", "abc", "32.0.16.\u00b2\u00b3\u2074\u2075\u2076",
    "32.0.16.\u0661\u0666\u0669\u0662", "32.0.16.+1692", "32.0.16. 1692", "32.0.1x.12345",
    "a.b.c.12345", "a.b..12345", "1.2.3.0001", "32.0.16.\u2460\u2461", "32.0.\u0661\u0666.1692",
    "10.0.26100.4768", "0.0.0.0", "99.99.99.99999", "32.0.16.1692 ", " 32.0.16.1692",
]
NUMBERS = DRIVERS + [
    "616.92", " 616 .92", "+616.-92", "1_0.2", "1__0", "_1", "1_", "616.92.", "\u0666\u0661\u0666.\u0669\u0662",
    "99999999999999999999999.1", "-0.0", "0x10", "616.\u00b2", "\u00a0616\u3000.92", "\x1c616", "6\u0301", "-", "+",
    "--1", "007.08", "616.92.0", "616",
]
WANTS = ["616.56", "616.92", "621.40", "581.80", "600", "616.56.1", "abc", "", "616.5_6", " 616.56"]
HAVES = ["616.56", "616.92", "621.40", "581.80", "1000.00", "616", "616.56.0", "x.y", "616.56 ", "-1.0",
         None, "", 0, 5]

LABELS = ["310.8.0", "310.8.0-RTX40", "310.8.SF", "310.8.SF-v2", "other"]


def _entry(lab, i=0):
    return {"label": lab, "url": f"https://example.invalid/{lab}/{i}"}


def entry_lists():
    base = [_entry(l) for l in LABELS]
    for perm in itertools.permutations(base):
        yield list(perm)
    yield [_entry("310.8.0"), _entry("310.8.0"), _entry("other")]
    yield [_entry("310.8.0", 1), _entry("310.8.0", 2), _entry("310.8.SF"), _entry("310.8.SF-v2")]
    yield [_entry("other"), _entry("310.8.SF"), _entry("other")]
    yield [{"label": "310.8.0"}, {"label": "310.8.0"}]
    yield [{"label": 5}, {"label": None}, {"label": "310.8.0"}]
    yield [{"nolabel": 1}, {"label": "310.8.0"}]
    yield [{"label": "310.8.0"}, {"nolabel": 1}]
    yield [{"label": "310.8.0"}, "str"]
    yield ["str"]
    yield [1, 2]
    yield [None]
    yield [[{"label": "310.8.0"}]]
    yield [{"label": "310.8.0 "}, {"label": "310.8.0-rtx40"}]
    for odd in ([], None, "", 0, 0.0, False, {}, "abc", {"label": "310.8.0"}, 5, True):
        yield odd


# ------------------------------------------------------------ fatbins

MAGIC = struct.pack("<I", 0xBA55ED50)


def fatbin(entries, hsize=16, fatsize=None, version=1):
    """entries: (ehdr, payload_len, {offset: u32}) -> bytes of one fatbin."""
    body = bytearray()
    for ehdr, plen, fields in entries:
        e = bytearray(ehdr if ehdr >= 16 else 16)
        struct.pack_into("<HHI", e, 0, 2, 0x101, ehdr)
        struct.pack_into("<Q", e, 8, plen)
        for off, val in fields.items():
            if off + 4 > len(e):
                e.extend(b"\0" * (off + 4 - len(e)))
            struct.pack_into("<I", e, off, val)
        body += e + b"\xAB" * min(plen, 4096)
    if fatsize is None:
        fatsize = len(body)
    head = MAGIC + struct.pack("<HHQ", version, hsize, fatsize)
    head += b"\0" * max(0, hsize - 16)
    return bytes(head) + bytes(body)


def ent(sm, at=24, ehdr=64, plen=128):
    return (ehdr, plen, {at: sm})


def fatbin_files(base: Path) -> list[Path]:
    d = base / "fatbin"
    out = []

    def f(name, data):
        out.append(touch(d / name, data))

    pre = b"MZ" + b"\0" * 1000
    f("rtx50.dll", pre + fatbin([ent(120), ent(120), ent(100)]))
    f("rtx40.dll", pre + fatbin([ent(89), ent(120)]))
    f("sf.dll", pre + fatbin([ent(75), ent(86), ent(89), ent(120)]) + b"\0" * 64)
    f("sf_split.dll", pre + fatbin([ent(75)]) + b"\0" * 50 + fatbin([ent(86)]) + fatbin([ent(89)]))
    f("at28.dll", pre + fatbin([(64, 128, {24: 999, 28: 89})]))
    f("at20.dll", pre + fatbin([(64, 128, {24: 7, 28: 9, 20: 86})]))
    f("at24_and_28.dll", pre + fatbin([(64, 128, {24: 75, 28: 89})]))
    f("unknown_sm.dll", pre + fatbin([ent(999), ent(123), ent(0)]))
    f("old_sms.dll", pre + fatbin([ent(50), ent(52), ent(53), ent(60), ent(61), ent(62), ent(70), ent(72), ent(101), ent(121), ent(87), ent(90), ent(80)]))
    f("hsize15.dll", pre + fatbin([ent(89)], hsize=15))
    f("hsize64.dll", pre + fatbin([ent(89)], hsize=64))
    f("hsize_huge.dll", pre + fatbin([ent(89)], hsize=60000))
    f("fatsize0.dll", pre + fatbin([ent(89)], fatsize=0))
    f("fatsize_huge.dll", pre + fatbin([ent(89)], fatsize=10 ** 9))
    f("fatsize_max.dll", pre + fatbin([ent(89)], fatsize=2 ** 64 - 1))
    f("fatsize_small.dll", pre + fatbin([ent(89), ent(120)], fatsize=40))
    f("ehdr_small.dll", pre + fatbin([(23, 128, {24: 89})]))
    f("ehdr24.dll", pre + fatbin([(24, 128, {20: 89})]))
    f("ehdr_big.dll", pre + fatbin([(4097, 128, {24: 89})]))
    f("ehdr4096.dll", pre + fatbin([(4096, 16, {24: 89})]))
    f("payload0.dll", pre + fatbin([(64, 0, {24: 89})]))
    f("payload_huge.dll", pre + fatbin([(64, 10 ** 12, {24: 89})]))
    f("stop_midway.dll", pre + fatbin([ent(75), (10, 5, {}), ent(89)]))
    f("magic_end.dll", pre + MAGIC)
    f("magic_trunc6.dll", pre + MAGIC + b"\x01\x00")
    f("magic_trunc10.dll", pre + MAGIC + b"\x01\x00\x10\x00\x05\x00")
    f("only_magic.dll", MAGIC)
    f("magic_twice.dll", MAGIC + MAGIC + MAGIC + struct.pack("<HHQ", 1, 16, 100))
    f("overlap.dll", pre + fatbin([ent(89)])[:20] + fatbin([ent(120)]))
    # the entry sits 20 bytes before EOF: its sm offsets run past the end
    tail = MAGIC + struct.pack("<HHQ", 1, 16, 200) + struct.pack("<HHIQ", 2, 0x101, 64, 16) + struct.pack("<I", 89)
    f("sm_past_eof.dll", pre + tail)
    tail2 = MAGIC + struct.pack("<HHQ", 1, 16, 200) + struct.pack("<HHIQ", 2, 0x101, 64, 16) + b"\0" * 6 + struct.pack("<I", 86)
    f("sm20_at_eof.dll", tail2)
    f("ehdr_trunc.dll", pre + MAGIC + struct.pack("<HHQ", 1, 16, 100) + b"\0\0\0\0\x40\0")
    f("loop_tight.dll", pre + fatbin([ent(89)] * 300))
    f("empty.dll", b"")
    f("zeros.dll", b"\0" * 4096)
    f("text.txt", "not a dll \u00e9 \ufeff")
    f("noise.dll", bytes((i * 7919 + 13) % 256 for i in range(200000)) + fatbin([ent(86)]))
    f("unicode_\u00e7\u00f6\u65e5.dll", pre + fatbin([ent(89)]))
    (d / "a_folder.dll").mkdir(parents=True, exist_ok=True)
    out.append(d / "a_folder.dll")
    out.append(d / "missing.dll")
    return out


def real_dlls(games: list[Path]) -> list[Path]:
    out = []
    root = Path(__file__).resolve().parent.parent.parent.parent
    for sub in ("_research", "_video"):
        out += sorted((root / sub).rglob("nvngx_dlss*.dll"))
    cache = Path(os.environ.get("LOCALAPPDATA", "")) / "dlss5-autopilot" / "cache"
    if cache.is_dir():
        out += sorted(cache.rglob("nvngx_dlssnr*.dll"))[:10]
    for g in games:
        for dp, dirs, files in os.walk(g):
            if dp.count(os.sep) - str(g).count(os.sep) >= 5:
                dirs[:] = []
            for fn in files:
                if fn.lower().startswith("nvngx_dlss") and fn.lower().endswith(".dll"):
                    out.append(Path(dp) / fn)
    return list(dict.fromkeys(out))


# ------------------------------------------------------------ registries

def _desc(v):
    return {"DriverDesc": v}


def registries():
    nv = lambda n, v: {"name": n, "values": {"DriverDesc": n and v[0], "DriverVersion": v[1]}}  # noqa: E731
    yield {"missing": True}
    yield {"keys": []}
    yield {"keys": [{"name": "0000", "values": {"DriverDesc": "NVIDIA GeForce RTX 4060 Ti", "DriverVersion": "32.0.16.1692"}},
                    {"name": "0001", "values": {"DriverDesc": "AMD Radeon(TM) Graphics", "DriverVersion": "31.0.24033.1003"}},
                    {"name": "Configuration", "values": {"DriverDesc": "NVIDIA bogus", "DriverVersion": "99.99.99.99999"}},
                    {"name": "Properties", "deny": True}]}
    # #242: an old 581.80 entry next to the live 616.92
    yield {"keys": [{"name": "0000", "values": {"DriverDesc": "NVIDIA GeForce GTX 1660", "DriverVersion": "31.0.15.8180"}},
                    {"name": "0001", "values": {"DriverDesc": "NVIDIA GeForce RTX 4070", "DriverVersion": "32.0.16.1692"}},
                    {"name": "0002", "values": {"DriverDesc": "NVIDIA GeForce RTX 3070", "DriverVersion": "32.0.15.6094"}}]}
    yield {"keys": [{"name": "0001", "values": {"DriverDesc": "NVIDIA GeForce RTX 4070", "DriverVersion": "32.0.16.1692"}},
                    {"name": "0000", "values": {"DriverDesc": "NVIDIA GeForce GTX 1660", "DriverVersion": "31.0.15.8180"}}]}
    yield {"keys": [{"name": "0000", "values": {"DriverDesc": "NVIDIA A", "DriverVersion": "abc"}},
                    {"name": "0001", "values": {"DriverDesc": "NVIDIA B", "DriverVersion": "32.0.16.1692"}},
                    {"name": "0002", "values": {"DriverDesc": "NVIDIA C", "DriverVersion": ""}}]}
    yield {"keys": [{"name": "0000", "values": {"DriverDesc": "NVIDIA A", "DriverVersion": ""}}]}
    yield {"keys": [{"name": "0000", "values": {"DriverDesc": "NVIDIA A", "DriverVersion": "abc"}},
                    {"name": "0001", "values": {"DriverDesc": "NVIDIA B", "DriverVersion": "xyz"}}]}
    yield {"keys": [{"name": "0000", "values": {"DriverDesc": "NVIDIA A"}},
                    {"name": "0001", "values": {"DriverVersion": "32.0.16.1692"}},
                    {"name": "0002", "deny": True, "values": {"DriverDesc": "NVIDIA C", "DriverVersion": "32.0.16.1692"}},
                    {"name": "0003", "values": {"DriverDesc": "nvidia lower", "DriverVersion": "32.0.15.1000"}}]}
    yield {"keys": [{"name": "0000", "values": {"DriverDesc": 12345, "DriverVersion": "1.2.3.4"}},
                    {"name": "0001", "values": {"DriverDesc": ["NVIDIA RTX 4090", "x"], "DriverVersion": 321}},
                    {"name": "0002", "values": {"DriverDesc": {"bytes": [78, 86, 73, 68, 73, 65, 0, 39, 255]}, "DriverVersion": ["32", "0"]}},
                    {"name": "0003", "values": {"DriverDesc": None, "DriverVersion": None}},
                    {"name": "0004", "values": {"DriverDesc": ["it's", "a \"q\"", "back\\slash", "tab\t"], "DriverVersion": "1"}},
                    {"name": "0005", "values": {"DriverDesc": {"bytes": [39, 34, 92, 10, 65]}, "DriverVersion": "2"}},
                    {"name": "0006", "values": {"DriverDesc": "NVIDIA \u00e7\u00f6\u65e5", "DriverVersion": {"bytes": []}}}]}
    yield {"keys": [{"name": "00a1", "values": {"DriverDesc": "NVIDIA GeForce RTX 4090", "DriverVersion": "32.0.16.1692"}},
                    {"name": "", "values": {"DriverDesc": "NVIDIA GeForce RTX 3090", "DriverVersion": "32.0.16.1692"}},
                    {"name": "\u0660\u0660\u0660\u0661", "values": {"DriverDesc": "NVIDIA GeForce RTX 2060", "DriverVersion": "32.0.15.6094"}},
                    {"name": "\u00b2", "values": {"DriverDesc": "NVIDIA GeForce RTX 2070", "DriverVersion": "32.0.15.7000"}},
                    {"name": " 0002", "values": {"DriverDesc": "NVIDIA GeForce RTX 2080", "DriverVersion": "32.0.15.8000"}}]}
    yield {"keys": [nv(f"{i:04d}", (f"NVIDIA GeForce RTX {2060 + i}", d)) for i, d in enumerate(DRIVERS)]}
    yield {"keys": [{"name": "0000", "values": {"DriverDesc": "NVIDIA X", "DriverVersion": "1.2.3.4"}},
                    {"name": "0001", "values": {"DriverDesc": "NVIDIA Y", "DriverVersion": "1.2.3.4"}},
                    {"name": "0002", "values": {"DriverDesc": "NVIDIA Z", "DriverVersion": "1.2.3"}}]}
    yield {"keys": [{"name": "0000", "values": {"DriverDesc": "Intel(R) UHD Graphics", "DriverVersion": "31.0.101.5186"}}]}


class _FakeKey:
    def __init__(self, node):
        self.node = node

    def __enter__(self):
        return self

    def __exit__(self, *a):
        return False


def fake_winreg(reg):
    import types
    m = types.ModuleType("winreg")
    m.HKEY_LOCAL_MACHINE = object()

    def OpenKey(root, sub, *a):
        if root is m.HKEY_LOCAL_MACHINE:
            if reg.get("missing"):
                raise FileNotFoundError(2, "missing")
            return _FakeKey(reg)
        for k in root.node.get("keys", []):
            if k.get("name") == sub:
                if k.get("deny"):
                    raise PermissionError(5, "denied")
                return _FakeKey(k)
        raise FileNotFoundError(2, "missing")

    def EnumKey(h, i):
        keys = h.node.get("keys", [])
        if i >= len(keys):
            raise OSError(259, "no more")
        return keys[i]["name"]

    def QueryValueEx(h, name):
        vals = h.node.get("values", {})
        if name not in vals:
            raise FileNotFoundError(2, "missing")
        v = vals[name]
        if isinstance(v, dict):
            v = bytes(v.get("bytes", []))
        return v, 1

    m.OpenKey, m.EnumKey, m.QueryValueEx = OpenKey, EnumKey, QueryValueEx
    return m


def sysroots(base: Path) -> list[Path]:
    out = []
    none = base / "sysroot_none"
    none.mkdir(parents=True, exist_ok=True)
    out.append(none)
    out.append(base / "sysroot_missing")
    g = base / "sysroot_garbage"
    touch(g / "System32" / "nvapi64.dll", b"MZ garbage")
    out.append(g)
    dd = base / "sysroot_dir"
    (dd / "System32" / "nvapi64.dll").mkdir(parents=True, exist_ok=True)
    out.append(dd)
    sysdir = Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32"
    for src in ("nvapi64.dll", "kernel32.dll", "dxgi.dll", "user32.dll", "notepad.exe", "nvcuda.dll"):
        p = sysdir / src
        if p.is_file():
            r = base / f"sysroot_{src.replace('.', '_')}"
            (r / "System32").mkdir(parents=True, exist_ok=True)
            shutil.copyfile(p, r / "System32" / "nvapi64.dll")
            out.append(r)
    return out


# ------------------------------------------------------------ answers

def _patched(names, fn):
    old = gpu._adapters
    gpu._adapters = lambda: list(names)
    try:
        return fn()
    finally:
        gpu._adapters = old


def _with_reg(reg, sysroot, fn):
    old_mod = sys.modules.get("winreg")
    old_root = os.environ.get("SystemRoot")
    sys.modules["winreg"] = fake_winreg(reg)
    if sysroot is not None:
        os.environ["SystemRoot"] = sysroot
    gpu._DRIVER.clear()
    try:
        return fn()
    finally:
        gpu._DRIVER.clear()
        if old_mod is not None:
            sys.modules["winreg"] = old_mod
        if old_root is not None:
            os.environ["SystemRoot"] = old_root


def _answer(req: dict):
    op = req["op"]
    if op == "sm_for_name":
        return gpu.sm_for_name(req["name"])
    if op == "no_tensor_cores":
        return gpu.no_tensor_cores(req["name"])
    if op == "no_dlss":
        return gpu.no_dlss(req["name"], req["sm"])
    if op == "detect_from":
        return list(_patched(req["names"], gpu.detect))
    if op == "no_dlss_here_from":
        return _patched(req["names"], gpu.no_dlss_here)
    if op == "other_vendor_from":
        return _patched(req["names"], gpu.other_vendor)
    if op == "amd_arch":
        return gpu.amd_arch(req["name"])
    if op == "amd_card_from":
        return list(gpu.amd_card_from(req["names"]))
    if op == "amd_refusal":
        return gpu.amd_refusal(req["name"], req["arch"])
    if op == "label":
        return gpu.label(req["sm"])
    if op == "build_words":
        return [gpu.build_label(req["name"]), gpu.other_build(req["name"]),
                gpu.build_label(req["name"], ("310.9.16-nvidia", "310.8.0"))]
    if op == "tier_note":
        return gpu.tier_note(req["sm"], req.get("chosen", ""))
    if op == "marketing":
        return gpu._marketing(req["raw"])
    if op == "as_number":
        return [str(x) for x in gpu._as_number(req["v"])]
    if op == "driver_at_least":
        gpu._DRIVER.clear()
        return gpu.driver_at_least(req["want"], req["have"])
    if op == "order_dlssnr":
        return gpu.order_dlssnr(req["entries"], req["sm"])
    if op == "dll_architectures":
        return sorted(gpu.dll_architectures(Path(req["path"])))
    if op == "check":
        return list(gpu.check(Path(req["path"]), req["sm"]))
    if op == "adapters_reg":
        return _with_reg(req["reg"], None, gpu._adapters)
    if op == "driver_version_reg":
        return _with_reg(req["reg"], req["sysroot"], gpu.driver_version)
    if op == "adapters":
        return gpu._adapters()
    if op == "detect":
        return list(gpu.detect())
    if op == "no_dlss_here":
        return gpu.no_dlss_here()
    if op == "other_vendor":
        return gpu.other_vendor()
    if op == "driver_version":
        gpu._DRIVER.clear()
        return gpu.driver_version()
    if op == "hdr_on":
        return gpu.hdr_on()
    if op == "amd_answer":
        return gpu.AMD_ANSWER
    if op == "adapter_entry":
        return gpu.adapter_entry(req["desc"])
    if op == "luid_text":
        return gpu.luid_text(req["high"], req["low"])
    if op == "list_adapters":
        return gpu.list_adapters()
    if op == "second_gpu_nr":
        return gpu.second_gpu_nr(req["adapters"])
    if op == "log_adapters":
        return gpu.log_adapters(req["text"])
    if op == "adapter_split":
        return gpu.adapter_split(req["text"])
    raise LookupError(op)


def py_answer(req: dict):
    try:
        return {"ok": _answer(req)}
    except LookupError as e:
        if type(e) is LookupError:
            return {"err": f"unknown op {req['op']}"}
        return {"err": type(e).__name__}
    except Exception as e:
        return {"err": type(e).__name__}


def requests(base: Path, games: list[Path]):
    for op in ("adapters", "detect", "no_dlss_here", "other_vendor", "driver_version", "hdr_on", "amd_answer",
               "list_adapters"):
        yield {"op": op}
    yield from second_gpu_requests()
    for n in NAMES + ODD_NAMES:
        yield {"op": "sm_for_name", "name": n}
        yield {"op": "no_tensor_cores", "name": n}
        sm = gpu.sm_for_name(n) if isinstance(n, str) else None
        yield {"op": "no_dlss", "name": n, "sm": sm}
        for s in (None, 61, 74, 75, "x", [1], True):
            yield {"op": "no_dlss", "name": n, "sm": s}
        if isinstance(n, str):
            yield {"op": "detect_from", "names": [n]}
            yield {"op": "no_dlss_here_from", "names": [n]}
            yield {"op": "other_vendor_from", "names": [n]}
            yield {"op": "amd_arch", "name": n}
            yield {"op": "amd_card_from", "names": [n]}
    lists = [[]] + [list(p) for p in itertools.product(PAIR_POOL, repeat=2)]
    lists += [[g, a, b] for g in IGPUS for a, b in itertools.combinations(PAIR_POOL[:16], 2)]
    lists += [list(reversed(x)) for x in lists if len(x) == 3]
    for names in lists:
        for op in ("detect_from", "no_dlss_here_from", "other_vendor_from", "amd_card_from"):
            yield {"op": op, "names": names}
    for n in AMD_NAMES:
        yield {"op": "amd_arch", "name": n}
        yield {"op": "amd_card_from", "names": [n]}
        yield {"op": "amd_card_from", "names": [n, "AMD Radeon(TM) Graphics"]}
        yield {"op": "amd_card_from", "names": ["AMD Radeon RX 6800", n]}
        yield {"op": "amd_card_from", "names": [n, "NVIDIA GeForce RTX 4060 Ti"]}
        # an NVIDIA card sm_for_name cannot read is still NVIDIA (gate 3.0)
        for nv in ("NVIDIA GeForce GTX 970", "NVIDIA GeForce MX450", "Quadro K2200", "GeForce 940MX"):
            yield {"op": "amd_card_from", "names": [nv, n]}
    for n in (None, "", "AMD Radeon RX 580", "AMD Radeon RX 9070 XT"):
        for a in (None, "old", "rdna3", "rdna4", "x"):
            yield {"op": "amd_refusal", "name": n, "arch": a}
    for s in SMS + list(range(60, 130)):
        yield {"op": "label", "sm": s}
        for c in ("", "310.8.0", "310.9.16", "310.9.16-nvidia"):
            yield {"op": "tier_note", "sm": s, "chosen": c}
    for raw in DRIVERS:
        yield {"op": "marketing", "raw": raw}
        yield {"op": "as_number", "v": gpu._marketing(raw)}
    for v in NUMBERS:
        yield {"op": "as_number", "v": v}
    for want in WANTS:
        for have in HAVES:
            yield {"op": "driver_at_least", "want": want, "have": have}
    for h in ("616.56", None):
        for w in (5, None, ["616"]):
            yield {"op": "driver_at_least", "want": w, "have": h}
    for n in ("310.9.16", "310.9.16-nvidia", "310.8.0-RTX40", "310.8.SF-v2", ""):
        yield {"op": "build_words", "name": n}
    for entries in entry_lists():
        for s in (None, 61, 75, 86, 89, 90, 120, 121, 200, "x", [1], True, 89.0):
            yield {"op": "order_dlssnr", "entries": entries, "sm": s}
    for f in fatbin_files(base) + real_dlls(games):
        yield {"op": "dll_architectures", "path": str(f)}
        for s in (None, 61, 75, 86, 89, 120, 121, 999, "x", [1], True, 89.0):
            yield {"op": "check", "path": str(f), "sm": s}
    roots = sysroots(base)
    for reg in registries():
        yield {"op": "adapters_reg", "reg": reg}
        for r in roots:
            yield {"op": "driver_version_reg", "reg": reg, "sysroot": str(r)}


# --- adapters and NR on a second GPU (3.0) ---------------------------------
ADAPTER_NAMES = ["NVIDIA GeForce RTX 4060 Ti", "AMD Radeon(TM) Graphics", "AMD Radeon RX 7900 XTX",
                 "Intel(R) UHD Graphics 770", "NVIDIA GeForce GTX 1650", "NVIDIA GeForce GTX 1080",
                 "NVIDIA GeForce RTX 5090", "  NVIDIA GeForce RTX 3060  ", " NVIDIA RTX A4000 ",
                 "Microsoft Basic Render Driver", "", "x" * 300, "NVIDIA é RTX 4090"]
VENDOR_IDS = [0x10DE, 0x1002, 0x1022, 0x8086, 0x1414, 0x5143, 0, 1, -1, 0xFFFF, 0x1_0000_10DE, 2 ** 40]
LUIDS = [0, 1, 0x125FC, 0x7FFFFFFF, 0xFFFFFFFF, -1, -2 ** 31, 2 ** 32 + 5, 2 ** 62]
FEEDER_LINES = [
    "[host] device adapter: NVIDIA GeForce RTX 4060 Ti  LUID 00000000:000125FC  PCI 10DE:2803  driver 616.92 "
    "(DXGI's default adapter)",
    "02:18:00.602  [feed] private device adapter: NVIDIA GeForce RTX 4060 Ti  LUID 00000000:000125FC  PCI 10DE:2803",
    "[feed] adapter: NVIDIA GeForce RTX 4060 Ti  LUID 00000000:000125FC  vram=7949 MB",
    "[feed] adapter: AMD Radeon(TM) Graphics  LUID 00000000:00016043  vram=485 MB",
    "[feed] private (DXGI's default) device adapter: AMD Radeon(TM) Graphics  LUID 00000000:00016043  PCI",
    "[feed] same (the game's) device adapter: NVIDIA GeForce RTX 5090  LUID 0000ffff:abcdef01  PCI",
    "[feed] about to create the private device on DXGI's default adapter: X  LUID 00000000:00000001  PCI 1:2",
    "[host] device adapter: Intel(R) UHD Graphics  LUID 00000000:0000AAAA  PCI 8086:4680",
    "[host] private device adapter: X  LUID 00000000:00000002",
    "[feed32] Direct3D 10.1 game: private D3D11 relay device created on adapter LUID 00000000:000125FC, ",
    "[feed] adapter: é card   split  LUID 00000000:00000003",
    "[feed] adapter: two  spaces  LUID 00000000:00000004  LUID 00000000:00000005",
    "[feed] adapter:  LUID 00000000:00000006", "[feed] adapter: x  LUID 0000000:00000007",
    "[feed] weird device adapter: Y  LUID 00000000:00000008", "[FEED] adapter: Z  LUID 00000000:00000009",
]


def second_gpu_requests():
    for name in ADAPTER_NAMES:
        for vid in VENDOR_IDS:
            yield {"op": "adapter_entry", "desc": {"name": name, "vendor_id": vid, "device_id": 0x2803,
                                                   "vram": 8 << 30, "luid_high": 0, "luid_low": 0x125FC}}
    for h in LUIDS:
        for lo in LUIDS:
            yield {"op": "luid_text", "high": h, "low": lo}
            yield {"op": "adapter_entry", "desc": {"name": "NVIDIA GeForce RTX 4090", "vendor_id": 0x10DE,
                                                   "luid_high": h, "luid_low": lo, "vram": lo}}
    for odd in ({}, {"name": 5, "vendor_id": "4318"}, {"name": None, "vendor_id": True, "vram": 1.5},
                {"name": ["x"], "device_id": -7, "vram": -1}, {"vendor_id": 4318.0}):
        yield {"op": "adapter_entry", "desc": odd}
    for odd in (None, [], "abc", 5):
        yield {"op": "adapter_entry", "desc": odd}
        yield {"op": "luid_text", "high": odd, "low": odd}
    entries = [gpu.adapter_entry({"name": n, "vendor_id": v}) for n, v in
               (("NVIDIA GeForce RTX 4060 Ti", 0x10DE), ("AMD Radeon(TM) Graphics", 0x1002),
                ("NVIDIA GeForce RTX 3090", 0x10DE), ("NVIDIA GeForce GTX 1650", 0x10DE))]
    for n in range(len(entries) + 1):
        for combo in itertools.permutations(entries, n):
            yield {"op": "second_gpu_nr", "adapters": list(combo)}
    for odd in ("ab", {"a": 1, "b": 2}, None, 5, [1, "x", None], [{"dlss": 1}, {"dlss": "true"}],
                [{"dlss": True}, {}], [[], {}]):
        yield {"op": "second_gpu_nr", "adapters": odd}
    for n in (1, 2, 3):
        for combo in itertools.permutations(FEEDER_LINES, n):
            for sep in ("\n", "\r\n"):
                text = sep.join(combo)
                yield {"op": "log_adapters", "text": text}
                yield {"op": "adapter_split", "text": text}
    for odd in ("", None, 5, "\r\r", " ".join(FEEDER_LINES), "\x1c".join(FEEDER_LINES)):
        yield {"op": "log_adapters", "text": odd}
        yield {"op": "adapter_split", "text": odd}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
def _no_dlss_here_fixed(all_names):
    """gpu-names: core/'s no_dlss_here over the names sm_for_name reads."""
    names = [n for n in all_names
             if any(w in n.upper() for w in ("NVIDIA", "GEFORCE", "RTX", "QUADRO"))]
    if any(gpu.sm_for_name(n) is None and not gpu.no_tensor_cores(n) for n in names):
        return None
    if not names:
        return None
    best = max(names, key=lambda n: (gpu.sm_for_name(n) or 0, not gpu.no_tensor_cores(n)))
    return gpu.no_dlss(best, gpu.sm_for_name(best))


def py_fixed(req):
    if req.get("op") != "no_dlss_here_from" or not all(isinstance(n, str) for n in req.get("names") or ()):
        return None
    try:
        return {"id": "gpu-names", "ans": {"ok": _no_dlss_here_fixed(req["names"])}}
    except Exception as e:
        return {"id": "gpu-names", "ans": {"err": type(e).__name__}}


FIXED = [
    {"id": "gpu-names", "req": {"op": "no_dlss_here_from", "names": ["GeForce GTX 1650"]},
     "py": {"ok": None},
     "rs": {"ok": "GeForce GTX 1650 has no tensor cores - NVIDIA's driver does not offer DLSS on it, "
                  "so DLSS 5 cannot run on it with any route. It needs an RTX card (RTX 20 or newer)."}},
]
