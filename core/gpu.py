"""NVIDIA GPU detection and nvngx_dlssnr.dll compatibility checking.

WHY THIS EXISTS
---------------
The CUDA code inside the leaked DLSS 5 neural rendering library is compiled
for specific GPU architectures. Pick a build that does not match your card and
DLSS simply never starts. Measured by parsing the rhi-repo releases:

    310.8.0         -> RTX 50 only
    310.8.0-RTX40   -> RTX 40 + 50
    310.8.SF        -> RTX 20 + 30 + 40 + 50
    310.8.SF-v2     -> RTX 20 + 30 + 40 + 50

This table is NOT hard-coded: we read the fatbin records inside the downloaded
file and detect which architectures it actually carries code for, so new
releases work correctly too.
"""
from __future__ import annotations

import collections
import re
import struct
from pathlib import Path

# CUDA compute capability -> human-readable card family
SM_NAMES = {
    75:  "RTX 20 / GTX 16 (Turing)",
    80:  "A100 (Ampere DC)",
    86:  "RTX 30 (Ampere)",
    87:  "Orin",
    89:  "RTX 40 (Ada Lovelace)",
    90:  "H100 (Hopper)",
    100: "Blackwell (data centre)",
    120: "RTX 50 (Blackwell)",
    121: "Blackwell",
}
KNOWN_SM = set(SM_NAMES) | {50, 52, 53, 60, 61, 62, 70, 72, 101}

_FATBIN_MAGIC = struct.pack("<I", 0xBA55ED50)


# ------------------------------------------------------------ card detection

def _adapters() -> list[str]:
    """Display adapter names from the registry (no third-party dependency)."""
    names: list[str] = []
    try:
        import winreg
        key = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}"
        with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, key) as root:
            i = 0
            while True:
                try:
                    sub = winreg.EnumKey(root, i)
                except OSError:
                    break
                i += 1
                if not sub.isdigit():
                    continue
                try:
                    with winreg.OpenKey(root, sub) as k:
                        names.append(str(winreg.QueryValueEx(k, "DriverDesc")[0]))
                except OSError:
                    continue
    except Exception:
        pass
    return names


def sm_for_name(name: str) -> int | None:
    """Derive the CUDA architecture number from a card name."""
    n = name.upper()
    if "NVIDIA" not in n and "GEFORCE" not in n and "RTX" not in n and "QUADRO" not in n:
        return None
    # Workstation cards name the architecture, and their model numbers are
    # not GeForce series: "RTX 2000 Ada" is Ada (sm_89), not Turing, and
    # "RTX 5000 Ada" is not an RTX 50 (gate 2.0.5).
    if re.search(r"\bADA\b", n):
        return 89
    if "BLACKWELL" in n:
        return 120
    if re.search(r"RTX\s*A\d{3,4}\b", n):
        return 86                  # RTX A2000-A6000: Ampere
    if "QUADRO RTX" in n or "TITAN RTX" in n:
        return 75                  # Quadro RTX 3000-8000, TITAN RTX: Turing
    m = re.search(r"(?:RTX|GTX)\s*(\d{3,4})", n)
    if m:
        num = int(m.group(1))
        if 5000 <= num <= 5999:
            return 120
        if 4000 <= num <= 4999:
            return 89
        if 3000 <= num <= 3999:
            return 86
        if 2000 <= num <= 2999 or 1600 <= num <= 1699:
            return 75
        if 1000 <= num <= 1099:
            return 61          # Pascal - DLSS 5 will not run anyway
    return None


def detect() -> tuple[str | None, int | None]:
    """(card_name, sm) - (None, None) when there is no NVIDIA card."""
    best: tuple[str | None, int | None] = (None, None)
    for name in _adapters():
        sm = sm_for_name(name)
        if sm is not None:
            # Prefer the newest architecture (laptops list iGPU + dGPU), and
            # of two Turing cards the one with tensor cores.
            if best[1] is None or sm > best[1] or (
                    sm == best[1] and no_tensor_cores(best[0])
                    and not no_tensor_cores(name)):
                best = (name, sm)
    return best


def no_tensor_cores(name: str | None) -> bool:
    """A Turing card without tensor cores: GTX 16 (sm 75 like RTX 20, which
    the fatbin check needs), the MX 450/550 and the T400-T1200 workstation
    cards. The driver offers no DLSS on them at all. Nothing told a GTX 1650
    that before the install (#770)."""
    n = (name or "").upper()
    return bool(re.search(r"\bGTX\s*16\d{2}\b", n)
                or re.search(r"\bMX\s*[45]50\b", n)
                or re.search(r"(?:NVIDIA|QUADRO)\s+T(?:400|500|550|600|1000|1200|2000)\b", n))


def no_dlss_here() -> str | None:
    """no_dlss() for this PC, or None.

    Windows keeps the registry entry of a card that was taken out, so a
    GTX 1660 swapped for a card this tool cannot name still lists the 1660.
    While any NVIDIA adapter is one nothing can read, nothing is refused."""
    names = [n for n in _adapters() if "NVIDIA" in n.upper()]
    if any(sm_for_name(n) is None and not no_tensor_cores(n) for n in names):
        return None
    if not names:
        return None
    best = max(names, key=lambda n: (sm_for_name(n) or 0, not no_tensor_cores(n)))
    return no_dlss(best, sm_for_name(best))


def no_dlss(name: str | None, sm: int | None) -> str | None:
    """Why no route can run DLSS 5 on this card, or None.

    None for an unknown card too: the installer's own build check still
    decides there, and refusing a card nothing can name would refuse the
    people the detection got wrong."""
    if no_tensor_cores(name):
        return (f"{name} has no tensor cores - NVIDIA's driver does not offer "
                f"DLSS on it, so DLSS 5 cannot run on it with any route. It "
                f"needs an RTX card (RTX 20 or newer).")
    if sm is not None and sm < 75:
        return (f"{name or 'This card'} is older than RTX 20 and has no "
                f"tensor cores - DLSS 5 cannot run on it with any route.")
    return None


def other_vendor() -> str | None:
    """"AMD" / "Intel" when there is one and no NVIDIA card, else None.

    Worth telling apart because "no NVIDIA card detected" is not an answer
    to "does this work on my RX 7600" (issue #53), and the answer for AMD is
    a real one with a real reason.
    """
    if detect()[0]:
        return None
    names = " ".join(_adapters()).lower()
    if any(k in names for k in ("radeon", "amd ", "advanced micro")):
        return "AMD"
    if any(k in names for k in ("intel", "arc ")):
        return "Intel"
    return None


# AMD. TheAutomatic/DLSSNR-AMD runs DLSS 5's neural-rendering network on
# Radeon through Vulkan (vetted CLEAN 2026-12-12, see upstream_watch). It is
# the "amd" route (core/amdnr.py): RDNA4 is its main target, RDNA3 and
# RDNA3.5 run it on Windows as experimental; its Windows package does not
# support anything older, and its RDNA 2 port runs here only on the Deck.
# The two HIP projects this answer used to name (a runtime kept in a Discord
# channel, and a closed-source build) are still not fetchable.
AMD_ANSWER = (
    "This is an AMD card. DLSS 5's neural rendering normally runs inside "
    "NVIDIA's own nvngx_dlssnr.dll, which cannot run on Radeon - so on this "
    "card the tool installs TheAutomatic's DLSSNR-AMD instead (route 'amd'), "
    "which runs the same network on Radeon through Vulkan.\n"
    "  - Radeon RX 9000 (RDNA4): its main target;\n"
    "  - Radeon RX 7000 and the Radeon 700M/800M graphics (RDNA3 / RDNA3.5): "
    "experimental;\n"
    "  - older Radeon cards (RX 6000 and before): DLSSNR-AMD's Windows "
    "package does not support them; this tool runs its RDNA 2 port only on "
    "the Steam Deck.\n"
    "The model is read out of NVIDIA's nvngx_dlssnr.dll 310.9.16, which the "
    "tool downloads for it; that DLL is never loaded or run. DirectX 10/11/12 "
    "games go through ReShade, 64-bit games with a DLSS, FSR or XeSS option "
    "through OptiScaler."
)

# Radeon names by architecture, from model numbers only: "AMD Radeon(TM)
# Graphics" (an iGPU that names nothing) stays unknown.
_AMD_RDNA4 = (r"\bRX\s*90[5-9]0\b", r"\bAI\s*PRO\s*R9\d{3}\b")
_AMD_RDNA3 = (r"\bRX\s*7\d{3}\b", r"\bPRO\s*W7\d{3}\b",
              r"\bRADEON\s*(?:\(TM\)\s*)?7[4-8]0M\b",
              r"\bRADEON\s*(?:\(TM\)\s*)?8[4-9]0M\b",
              r"\bRADEON\s*(?:\(TM\)\s*)?80[4-6]0S\b")
_AMD_OLD = (r"\bRX\s*[56]\d{3}\b", r"\bRX\s*[45]\d0\b", r"\bVEGA\b",
            r"\bR[579]\s+\d{3}", r"\bPRO\s*W[56]\d{3}\b",
            r"\bRADEON\s*(?:\(TM\)\s*)?6[1-8]0M\b", r"\bHD\s*\d{4}\b")


def amd_arch(name: str | None) -> str | None:
    """"rdna4" / "rdna3" (3.5 included) / "old" for a Radeon name, None for
    anything else - another vendor, or a Radeon whose name has no model."""
    n = (name or "").upper()
    if "RADEON" not in n and not re.search(r"\bAMD\b", n):
        return None
    for arch, pats in (("rdna4", _AMD_RDNA4), ("rdna3", _AMD_RDNA3),
                       ("old", _AMD_OLD)):
        if any(re.search(p, n) for p in pats):
            return arch
    return None


_AMD_RANK = {"rdna4": 3, "rdna3": 2, None: 1, "old": 0}


def is_nvidia(name: str | None) -> bool:
    """An NVIDIA adapter by its name, whether or not its model is known."""
    n = (name or "").upper()
    return sm_for_name(n) is not None or any(k in n for k in ("NVIDIA", "GEFORCE", "QUADRO"))


def amd_card_from(names: list[str]) -> tuple[str | None, str | None]:
    """(name, arch) of the Radeon the amd route runs on, or (None, None).

    Only on a PC with no NVIDIA card: a laptop with a Radeon iGPU beside an
    RTX card runs NVIDIA's own routes. An NVIDIA card whose model
    sm_for_name cannot read (GTX 900, MX) is still an NVIDIA card - its
    answer is the NVIDIA one, never the amd route. Of several Radeons the
    newest; one whose model cannot be read comes back with arch None."""
    if any(is_nvidia(n) for n in names):
        return None, None
    best: tuple[str | None, str | None] = (None, None)
    for n in names:
        low = n.lower()
        if not any(k in low for k in ("radeon", "amd ", "advanced micro")):
            continue
        arch = amd_arch(n)
        if best[0] is None or _AMD_RANK[arch] > _AMD_RANK[best[1]]:
            best = (n, arch)
    return best


def amd_card() -> tuple[str | None, str | None]:
    return amd_card_from(_adapters())


def amd_refusal(name: str | None, arch: str | None) -> str | None:
    """Why the amd route cannot run on this Radeon, or None: RDNA4, RDNA3,
    and a Radeon whose model cannot be read (refusing that one would refuse
    the people the name table got wrong)."""
    if arch == "old":
        return (f"{name or 'This Radeon'} is older than RDNA3 (RX 7000). "
                f"DLSSNR-AMD runs on Radeon RX 9000 (RDNA4), and on RX 7000 "
                f"and the Radeon 700M/800M graphics (RDNA3 / RDNA3.5) as "
                f"experimental. Its Windows package does not support older "
                f"Radeon cards (RX 6000 and before); this tool runs its RDNA 2 "
                f"port only on the Steam Deck.")
    return None


def label(sm: int | None) -> str:
    return SM_NAMES.get(sm, "unknown") if sm is not None else "unknown"


def _marketing(raw: str) -> str:
    """"32.0.16.1692" -> "616.92"; anything else comes back as it was."""
    parts = str(raw).split(".")
    if len(parts) == 4 and parts[3].isdigit():
        digits = (parts[2][-1:] if parts[2] else "") + parts[3]
        if len(digits) >= 5:
            return f"{digits[:-2]}.{digits[-2:]}"
    return str(raw)


def _as_number(v: str) -> tuple:
    try:
        return tuple(int(x) for x in v.split("."))
    except ValueError:
        return ()


_DRIVER: list = []


def driver_version() -> str | None:
    """The NVIDIA driver version as people know it ("616.56"), or None.

    The driver's own nvapi64.dll in System32 carries the version of the
    driver that is installed now ("32.0.16.1692" -> 616.92). The display
    class in the registry was read first before 2.0, and it keeps an entry
    for every NVIDIA card or driver the PC ever had: #242's machine ran
    616.92 and the tool read an old 581.80 entry from it, then told that
    person to update their driver. The registry is the fallback now, and
    of several NVIDIA entries the newest is taken. Read once per run.
    """
    if _DRIVER:
        return _DRIVER[0]
    found = None
    try:
        import os
        from . import pe
        dll = Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32" / "nvapi64.dll"
        if dll.is_file():
            v = _marketing(pe.file_version(dll) or "")
            if _as_number(v):
                found = v
    except Exception:
        found = None
    if found is None:
        best = None
        try:
            import winreg
            key = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}"
            with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, key) as root:
                i = 0
                while True:
                    try:
                        sub = winreg.EnumKey(root, i)
                    except OSError:
                        break
                    i += 1
                    if not sub.isdigit():
                        continue
                    try:
                        with winreg.OpenKey(root, sub) as k:
                            desc = str(winreg.QueryValueEx(k, "DriverDesc")[0])
                            if "NVIDIA" not in desc.upper():
                                continue
                            v = _marketing(str(winreg.QueryValueEx(k, "DriverVersion")[0]))
                    except OSError:
                        continue
                    if best is None or _as_number(v) > _as_number(best):
                        best = v
        except Exception:
            best = None
        found = best
    _DRIVER.append(found)
    return found


def hdr_on() -> bool | None:
    """Is any display running in HDR right now? None when it cannot be told.

    Windows answers this through the display-config API: enumerate the
    active paths, then ask each target whether advanced colour is enabled.
    It matters because an HDR10 swapchain is R10G10B10A2_UNORM carrying PQ
    BT.2020, which is neither of the two things the neural pass assumed -
    the feeder's 0.15.1 release is the fix, and on anything older the bright
    parts of an HDR picture come out wrong.
    """
    import ctypes
    from ctypes import wintypes
    try:
        user32 = ctypes.WinDLL("user32", use_last_error=True)
    except OSError:
        return None

    class LUID(ctypes.Structure):
        _fields_ = [("LowPart", wintypes.DWORD), ("HighPart", wintypes.LONG)]

    class PATH_SOURCE(ctypes.Structure):
        _fields_ = [("adapterId", LUID), ("id", wintypes.UINT),
                    ("modeInfoIdx", wintypes.UINT),
                    ("statusFlags", wintypes.UINT)]

    class PATH_TARGET(ctypes.Structure):
        _fields_ = [("adapterId", LUID), ("id", wintypes.UINT),
                    ("modeInfoIdx", wintypes.UINT),
                    ("outputTechnology", wintypes.UINT),
                    ("rotation", wintypes.UINT), ("scaling", wintypes.UINT),
                    # DISPLAYCONFIG_RATIONAL: two 32-bit fields. A single
                    # 64-bit member is the same width but makes ctypes align
                    # the struct to 8, which moves everything after it and
                    # hands the API a target id it rejects (error 87).
                    ("refreshRateNum", wintypes.DWORD),
                    ("refreshRateDen", wintypes.DWORD),
                    ("scanLineOrdering", wintypes.UINT),
                    ("targetAvailable", wintypes.BOOL),
                    ("statusFlags", wintypes.UINT)]

    class PATH_INFO(ctypes.Structure):
        _fields_ = [("sourceInfo", PATH_SOURCE), ("targetInfo", PATH_TARGET),
                    ("flags", wintypes.UINT)]

    class MODE_INFO(ctypes.Structure):
        # Only the size matters here: the modes are never read, but
        # QueryDisplayConfig will not fill the paths without them.
        _fields_ = [("pad", ctypes.c_byte * 64)]

    class HEADER(ctypes.Structure):
        _fields_ = [("type", wintypes.UINT), ("size", wintypes.UINT),
                    ("adapterId", LUID), ("id", wintypes.UINT)]

    class ADVANCED_COLOR(ctypes.Structure):
        _fields_ = [("header", HEADER), ("value", wintypes.UINT),
                    ("colorEncoding", wintypes.UINT),
                    ("bitsPerColorChannel", wintypes.UINT)]

    QDC_ONLY_ACTIVE_PATHS = 0x2
    GET_ADVANCED_COLOR_INFO = 9
    try:
        n_path, n_mode = wintypes.UINT(0), wintypes.UINT(0)
        if user32.GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS,
                                              ctypes.byref(n_path),
                                              ctypes.byref(n_mode)):
            return None
        paths = (PATH_INFO * n_path.value)()
        modes = (MODE_INFO * n_mode.value)()
        if user32.QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS,
                                     ctypes.byref(n_path), paths,
                                     ctypes.byref(n_mode), modes, None):
            return None
        for i in range(n_path.value):
            info = ADVANCED_COLOR()
            info.header.type = GET_ADVANCED_COLOR_INFO
            info.header.size = ctypes.sizeof(ADVANCED_COLOR)
            info.header.adapterId = paths[i].targetInfo.adapterId
            info.header.id = paths[i].targetInfo.id
            if user32.DisplayConfigGetDeviceInfo(ctypes.byref(info)):
                continue
            # bit 1 is "advanced colour enabled"; bit 0 only says the display
            # is capable of it, which is not the same thing at all.
            if info.value & 0x2:
                return True
        return False
    except Exception:
        return None


def driver_at_least(want: str, have: str | None = None) -> bool | None:
    """Is the driver >= `want` ("616.56")? None when unknown.

    `have` is for callers that already read the version (and for tests):
    without it the installed one is looked up.
    """
    have = have or driver_version()
    if not have:
        return None
    try:
        h = tuple(int(x) for x in have.split("."))
        w = tuple(int(x) for x in want.split("."))
        return h >= w
    except ValueError:
        return None


# ------------------------------------------------------ which build for whom
#
# What each card actually needs, in plain terms:
#
#   RTX 50   NVIDIA's own 310.8.0 build: FP8 kernels for Blackwell, full
#            speed. The Game Ready driver from 3 September ships this same
#            file. Nothing patched is needed.
#   RTX 40   the 310.8.0-RTX40 build carries kernels re-targeted to sm_89 -
#            works, at a moderate extra cost per frame.
#   RTX 20/30  the 310.8.SF builds add an FP16 path for cards without FP8
#            tensor cores. Works, but heavy: expect the pass to cost roughly
#            half your frame rate at full model resolution.
#
# The fatbin check in check() is still the authority - these only decide the
# ORDER builds are tried in, so an RTX 50 gets the original rather than a
# patched build that also happens to list sm_120.

def order_dlssnr(entries: list[dict], sm: int | None) -> list[dict]:
    """Reorder the mirror's dlssnr builds so this card's best fit comes first."""
    if not entries:
        return entries
    if sm is not None and sm >= 120:
        prefer = ("310.8.0",)
    elif sm == 89:
        prefer = ("310.8.0-RTX40",)
    elif sm in (75, 86):
        prefer = ("310.8.SF-v2", "310.8.SF")
    else:
        return list(entries)
    first = [e for lab in prefer for e in entries if e["label"] == lab]
    rest = [e for e in entries if e not in first]
    return first + rest


# Runtime 310.9.16 comes as two builds of one name: NVIDIA's own file has code
# for RTX 50 only, ShortFuse's compatibility build has it for sm_75 to sm_120
# (read out of both files, 2026-12-22). #1088 picked the first on an RTX 4090
# and was told 310.9.16 cannot run there, with the other one line below it.
NR_NEW, NR_NEW_NVIDIA = "310.9.16", "310.9.16-nvidia"


def build_label(name: str, takes: tuple = ()) -> str:
    """A runtime build as the version list shows it. `takes`: the builds the
    route can read, when it reads the model out instead of running the file
    (amd) - which cards the file has code for says nothing there."""
    if takes:
        return name if name in takes else f"{name}  -  not for this route"
    if name == NR_NEW:
        return f"{name}  -  RTX 20 to 50, lighter"
    if name == NR_NEW_NVIDIA:
        return f"{name}  -  RTX 50 only, lighter"
    return name


def other_build(name: str) -> str:
    """What to pick instead of a build this card has no code for, or ""."""
    if name != NR_NEW_NVIDIA:
        return ""
    return (f"\n\nPick {NR_NEW} (without -nvidia) instead: the same model, with "
            f"code for RTX 20 to 50.")


def tier_note(sm: int | None, chosen: str = "") -> str | None:
    """One honest sentence about what this card gets, for the log and notes."""
    if sm is None:
        return None
    if chosen.startswith(NR_NEW) and sm >= 75:
        return None     # the sentences below are about the 310.8 builds
    if sm >= 120:
        return ("RTX 50: this is NVIDIA's own FP8 build, full speed. The "
                "3 September Game Ready driver ships the same runtime, but a "
                "game still needs the add-on to ask for neural rendering - "
                "swapping DLSS DLLs alone does nothing.")
    if sm == 89:
        return ("RTX 40: a community build with kernels re-targeted to your "
                "card. Works; expect a moderate frame-time cost.")
    if sm in (75, 86):
        return ("RTX 20/30: a community FP16 build - your card has no FP8 "
                "tensor path. Works, but heavy: roughly half your fps at full "
                "model resolution. Lower the work area / model resolution.")
    return "This card is below RTX 20; DLSS 5 will not run on it."


# ------------------------------------------------- file architecture scanning

def dll_architectures(path: Path) -> set[int]:
    """Supported sm versions, from the CUDA fatbin records inside the DLL.

    The cubins are compressed, so we read the sm field in the fatbin entry
    headers rather than ELF headers.
    """
    try:
        # Memory-map instead of loading 165 MB at once; the OS only pages in
        # what we actually touch.
        import mmap
        fh = open(path, "rb")
    except OSError:
        return set()
    try:
        d = mmap.mmap(fh.fileno(), 0, access=mmap.ACCESS_READ)
    except (OSError, ValueError):
        try:
            d = fh.read()
        except OSError:
            fh.close()
            return set()
    found: collections.Counter[int] = collections.Counter()
    off = 0
    while True:
        i = d.find(_FATBIN_MAGIC, off)
        if i < 0:
            break
        off = i + 4
        try:
            hsize = struct.unpack_from("<H", d, i + 6)[0]
            fatsize = struct.unpack_from("<Q", d, i + 8)[0]
            if hsize < 16 or not (0 < fatsize <= len(d)):
                continue
            p, end = i + hsize, i + hsize + fatsize
            while p < end - 32:
                ehdr = struct.unpack_from("<I", d, p + 4)[0]
                payload = struct.unpack_from("<Q", d, p + 8)[0]
                if ehdr < 24 or ehdr > 4096 or not (0 < payload <= len(d)):
                    break
                for so in (24, 28, 20):
                    if p + so + 4 > len(d):
                        continue
                    sm = struct.unpack_from("<I", d, p + so)[0]
                    if sm in KNOWN_SM:
                        found[sm] += 1
                        break
                p += ehdr + payload
        except Exception:
            continue
    try:
        if hasattr(d, "close"):
            d.close()
        fh.close()
    except Exception:
        pass
    return set(found)


def check(path: Path, sm: int | None) -> tuple[bool | None, str]:
    """(compatible, explanation). (None, ...) when it cannot be determined."""
    archs = dll_architectures(path)
    if not archs:
        return None, "could not read architectures from the file"
    listed = ", ".join(SM_NAMES.get(a, f"sm_{a}") for a in sorted(archs))
    if sm is None:
        return None, f"card not detected; file supports: {listed}"
    if sm in archs:
        return True, f"compatible with your card (file supports: {listed})"
    return False, (f"THIS BUILD WILL NOT RUN ON YOUR CARD. It contains no code for "
                   f"{label(sm)}. File supports: {listed}")


# ------------------------------------------------------------ adapters, and NR on a second GPU
#
# Asked for in 3.0: run NR on a second GPU. Checked against every component
# the tool installs (2026-12-13), and none can:
#   - DLSS5-Feeder: the host64 helper creates its device with a null adapter
#     (DXGI's default) and the add-on uses the game's; the frame crosses as
#     shared NT handles and shared D3D12 fences, which are same-adapter only.
#     The author answered the request itself (feeder issue #71, closed) and
#     #100 shows what a split does: "cross-process fence import failed".
#   - DLSS5-Reshade-AIO (standalone): matches the adapter LUID on purpose to
#     prevent cross-GPU sharing.
#   - DLSSNR-AMD: its Vulkan device is made on the adapter the game renders
#     with, matched by LUID (nr_pe_bridge.hpp); no override.
#   - OptiScaler: NR runs on the game's device; PreferDedicatedGpu moves the
#     GAME, not the NR pass.
# So the tool lists the adapters and says plainly that it cannot be done; it
# writes no setting, because nothing would read one.

VENDORS = {0x10DE: "NVIDIA", 0x1002: "AMD", 0x1022: "AMD", 0x8086: "Intel",
           0x1414: "Microsoft"}

SECOND_GPU_WHY = (
    "Not possible with the current components. The feeder, the standalone "
    "add-on, OptiScaler and DLSSNR-AMD all run NR on the GPU the game draws "
    "on: they share the game's frame and fences with it, and Windows cannot "
    "share those between two GPUs.")
ONE_GPU_WHY = "This PC has one GPU."


def _whole(v) -> int:
    """An int field of a DXGI description; anything else is 0."""
    return v if isinstance(v, int) and not isinstance(v, bool) else 0


def luid_text(high: int, low: int) -> str:
    """A LUID the way the feeder's logs print it: %08lX:%08lX, high first."""
    return f"{_whole(high) & 0xFFFFFFFF:08X}:{_whole(low) & 0xFFFFFFFF:08X}"


def adapter_entry(desc: dict) -> dict:
    """One DXGI adapter description as list_adapters reports it."""
    name = desc.get("name")
    name = name.strip() if isinstance(name, str) else ""
    vid = _whole(desc.get("vendor_id"))
    vendor = VENDORS.get(vid, f"{vid & 0xFFFFFFFF:04X}" if vid else "")
    sm = sm_for_name(name) if vendor == "NVIDIA" else None
    arch = label(sm) if sm is not None else (amd_arch(name) if vendor == "AMD" else None)
    return {
        "luid": luid_text(desc.get("luid_high"), desc.get("luid_low")),
        "name": name,
        "vendor": vendor,
        "vendor_id": vid,
        "device_id": _whole(desc.get("device_id")),
        "vram_mb": _whole(desc.get("vram")) >> 20,
        "sm": sm,
        "arch": arch,
        # NGX exists only on an NVIDIA card with tensor cores
        "dlss": vendor == "NVIDIA" and sm is not None and no_dlss(name, sm) is None,
    }


def _dxgi_descs() -> list[dict] | None:
    """The hardware adapters DXGI lists, in its order, or None."""
    try:
        import ctypes
        from ctypes import wintypes

        class GUID(ctypes.Structure):
            _fields_ = [("a", ctypes.c_uint32), ("b", ctypes.c_uint16),
                        ("c", ctypes.c_uint16), ("d", ctypes.c_ubyte * 8)]

        class DESC1(ctypes.Structure):
            _fields_ = [("Description", ctypes.c_wchar * 128),
                        ("VendorId", wintypes.UINT), ("DeviceId", wintypes.UINT),
                        ("SubSysId", wintypes.UINT), ("Revision", wintypes.UINT),
                        ("DedicatedVideoMemory", ctypes.c_size_t),
                        ("DedicatedSystemMemory", ctypes.c_size_t),
                        ("SharedSystemMemory", ctypes.c_size_t),
                        ("LuidLow", wintypes.DWORD), ("LuidHigh", wintypes.LONG),
                        ("Flags", wintypes.UINT)]

        # IID_IDXGIFactory1 {770aae78-f26f-4dba-a829-253c83d1b387}
        iid = GUID(0x770AAE78, 0xF26F, 0x4DBA,
                   (ctypes.c_ubyte * 8)(0xA8, 0x29, 0x25, 0x3C, 0x83, 0xD1, 0xB3, 0x87))
        dxgi = ctypes.WinDLL("dxgi")
        factory = ctypes.c_void_p()
        if dxgi.CreateDXGIFactory1(ctypes.byref(iid), ctypes.byref(factory)) != 0:
            return None

        def method(obj, index, *argtypes):
            vtbl = ctypes.cast(obj, ctypes.POINTER(ctypes.POINTER(ctypes.c_void_p)))[0]
            return ctypes.WINFUNCTYPE(ctypes.c_long, ctypes.c_void_p, *argtypes)(vtbl[index])

        out: list[dict] = []
        try:
            enum1 = method(factory, 12, wintypes.UINT, ctypes.POINTER(ctypes.c_void_p))
            for i in range(16):
                adapter = ctypes.c_void_p()
                if enum1(factory, i, ctypes.byref(adapter)) != 0:
                    break                    # DXGI_ERROR_NOT_FOUND: the end
                try:
                    d = DESC1()
                    if (method(adapter, 10, ctypes.POINTER(DESC1))(adapter, ctypes.byref(d)) == 0
                            and not d.Flags & 2):          # DXGI_ADAPTER_FLAG_SOFTWARE
                        out.append({"name": d.Description, "vendor_id": int(d.VendorId),
                                    "device_id": int(d.DeviceId),
                                    "vram": int(d.DedicatedVideoMemory),
                                    "luid_high": int(d.LuidHigh), "luid_low": int(d.LuidLow)})
                finally:
                    method(adapter, 2)(adapter)         # Release
        finally:
            method(factory, 2)(factory)
        return out
    except Exception:
        return None


def list_adapters() -> list[dict]:
    """Every hardware GPU DXGI lists, first = DXGI's default adapter."""
    return [adapter_entry(d) for d in _dxgi_descs() or []]


def second_gpu_nr(adapters: list[dict]) -> dict:
    """Can NR run on a second GPU here: never, with today's components.

    state "one_gpu" or "no_component"; `dlss_cards` counts the cards NGX
    would accept, so the UI can say what the machine has."""
    hw = [a for a in adapters if isinstance(a, dict)]
    return {
        "possible": False,
        "state": "one_gpu" if len(hw) < 2 else "no_component",
        "why": ONE_GPU_WHY if len(hw) < 2 else SECOND_GPU_WHY,
        "adapters": len(hw),
        "dlss_cards": sum(1 for a in hw if a.get("dlss") is True),
    }


# The feeder's own adapter lines (DLSS5-Feeder, LogHostAdapter and
# LogAdapterIdentity, and the D3D11 opener's game adapter):
#   [host] device adapter: <name>  LUID HHHHHHHH:LLLLLLLL  PCI ...
#   [feed] private device adapter: <name>  LUID ...
#   [feed] adapter: <name>  LUID ...                    (the game's, D3D11)
_ADAPTER_LINE = re.compile(
    r"\[(host|feed)\] (.*?)adapter: (.+?)  LUID ([0-9A-Fa-f]{8}:[0-9A-Fa-f]{8})")


def log_adapters(text) -> list[dict]:
    """The adapters a feeder log says its devices sit on, in order.

    who: "helper" (host64), "game" (the game's own adapter) or "nr" (the
    add-on's private NR device). "about to create ... on DXGI's default
    adapter" names a device that may never exist, so it is not one."""
    out: list[dict] = []
    for line in (text if isinstance(text, str) else "").splitlines():
        m = _ADAPTER_LINE.search(line)
        if not m:
            continue
        side, pre, name, luid = m.groups()
        if side == "host":
            if pre != "device ":
                continue
            who = "helper"
        elif pre == "":
            who = "game"
        elif pre.endswith(" device ") and not pre.startswith("about "):
            who = "game" if pre.startswith("same ") else "nr"
        else:
            continue
        out.append({"who": who, "name": name.strip(), "luid": luid.upper()})
    return out


def adapter_split(text: str) -> str | None:
    """One line when the feeder's devices landed on two different GPUs.

    The frame and the fences do not cross between GPUs (feeder #100), so a
    split is the cause, whatever the next failure line says."""
    seen: dict[str, str] = {}
    for a in log_adapters(text):
        seen.setdefault(a["luid"], a["name"])
    if len(seen) < 2:
        return None
    names = " and ".join(f"{n} ({l})" for l, n in seen.items())
    return (f"The feeder's devices are on two GPUs: {names}. They must be on "
            f"the same one - set the game and dlss5-feed-host64.exe to the "
            f"same GPU in Settings > System > Display > Graphics.")
