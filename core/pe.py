"""Windows PE (executable) inspection: bitness, import table, graphics API.

No third-party dependencies - the file is parsed by hand so you can audit
exactly what is read.
"""
from __future__ import annotations

import os
import re
import struct
import time
from pathlib import Path

from . import log

PE_X64 = 0x8664
PE_X86 = 0x014C

# Helper programs to skip when looking for the actual game executable.
_SKIP_PARTS = (
    # srcds: Valve's dedicated server, in the root beside the game (2.0.9)
    "srcds",
    "unins", "setup", "vcredist", "dxsetup", "dotnet", "prereq", "redist",
    "crashhandler", "crashreport", "crashpad", "easyanticheat", "battleye",
    "touchup", "installer", "activation", "cleanup", "helper", "webhelper",
    "unitycrashhandler", "ue4prereqsetup", "ue5prereqsetup", "epicwebhelper",
    # The feeder's 32-bit helper, which our own install puts under host64\.
    # Ranked above a 32-bit game executable it was taken for the game.
    "dlss5-feed-host",
    # DLSSNR-AMD's NR Control probe, which the amd route puts under
    # dlssnr-amd\ (pruned below as well).
    "nr_present_probe",
    # Bonus apps shipped beside the game (#497: HCEDigitalExtrasApp-Win64-
    # Shipping.exe won the tie against the game) - the same names the
    # folder walk already prunes as directories.
    "digitalextras", "extrasapp", "artbook", "soundtrack",
    # Unreal Engine's own tools, shipped beside some games (#1070: Enslaved
    # was installed beside UnrealLightmass.exe and never loaded).
    "lightmass", "shadercompileworker", "unrealfrontend", "unrealpak",
    "unrealinsights", "swarmagent", "unrealversionselector", "unrealcefsubprocess",
)


class PEError(Exception):
    pass


def file_version(path) -> str:
    """"310.8.0" - the version stamped in a DLL, or "" if it has none.

    Read from the file's own VS_FIXEDFILEINFO through Windows' version API,
    which is where NVIDIA stamps the DLSS build number. It is the only way
    to know what is in a game folder NOW: the install record says what this
    tool wrote, and a launcher that verifies its files puts its own copy
    back without telling anybody.

    A trailing zero is dropped, because NVIDIA writes 310.8.0 as 310.8.0.0
    and nobody calls it that.
    """
    if os.name != "nt":
        return ""
    try:
        import ctypes
        import ctypes.wintypes as w
        ver = ctypes.WinDLL("version", use_last_error=True)
        p = str(Path(path))
        size = ver.GetFileVersionInfoSizeW(w.LPCWSTR(p), None)
        if not size:
            return ""
        buf = ctypes.create_string_buffer(size)
        if not ver.GetFileVersionInfoW(w.LPCWSTR(p), 0, size, buf):
            return ""
        block = ctypes.c_void_p()
        length = ctypes.c_uint()
        if not ver.VerQueryValueW(buf, w.LPCWSTR("\\"),
                                  ctypes.byref(block), ctypes.byref(length)):
            return ""
        if length.value < 52:                    # a VS_FIXEDFILEINFO is 52
            return ""
        data = ctypes.string_at(block, length.value)
        sig, _sver, ms, ls = struct.unpack("<IIII", data[:16])
        if sig != 0xFEEF04BD:                    # not a fixed-info block
            return ""
        parts = [ms >> 16, ms & 0xFFFF, ls >> 16, ls & 0xFFFF]
        while len(parts) > 3 and parts[-1] == 0:
            parts.pop()
        return ".".join(str(n) for n in parts)
    except Exception:
        return ""


def exe_bitness(path: Path) -> int:
    """Return 32 or 64, read from the PE COFF header's Machine field.

    Reads only the few bytes it needs - pulling entire executables into
    memory while scanning hundreds of games would be pointlessly slow.
    """
    try:
        with open(path, "rb") as f:
            head = f.read(0x40)
            if len(head) < 0x40 or head[:2] != b"MZ":
                raise PEError("Not a Windows executable (no MZ signature).")
            (off,) = struct.unpack_from("<I", head, 0x3C)
            f.seek(off)
            sig = f.read(6)
            if len(sig) < 6 or sig[:4] != b"PE\0\0":
                raise PEError("No PE header found.")
            (machine,) = struct.unpack_from("<H", sig, 4)
    except OSError as e:
        raise PEError(f"Cannot read {path.name}: {e}") from e
    if machine == PE_X64:
        return 64
    if machine == PE_X86:
        return 32
    raise PEError(f"Unsupported machine type: 0x{machine:04x}")


def pe_imports(path: Path, delay: bool = False) -> list[str]:
    """Lower-cased DLL names from the executable's import table.

    `delay` reads the DELAY-LOAD table instead of the static one. A delay
    import is still a dependency the linker recorded - the loader just
    resolves it on first use - and some engines link d3d9.dll for something
    old while delay-loading the renderer they actually draw with (Grand
    Theft Auto V, issue #77: read as a DirectX 9 game and sent to a route
    that has nothing for it).

    Returns an empty list if anything cannot be parsed - that is not an
    error, just "unknown".
    """
    try:
        # Some game executables exceed 500 MB (e.g. Deathloop.exe at 486 MB)
        # and the import table can sit near the END of the file. Instead of
        # loading the file into memory we read only the few small regions we
        # need: PE header, section table, import descriptors, name strings.
        size = path.stat().st_size
        with open(path, "rb") as f:
            def at(offset: int, n: int) -> bytes:
                if offset < 0 or offset >= size:
                    return b""
                f.seek(offset)
                return f.read(n)

            head = at(0, 0x40)
            if len(head) < 0x40 or head[:2] != b"MZ":
                return []
            (pe,) = struct.unpack_from("<I", head, 0x3C)
            if at(pe, 4) != b"PE\0\0":
                return []

            coff = at(pe + 4, 20)
            if len(coff) < 20:
                return []
            n_sections = struct.unpack_from("<H", coff, 2)[0]
            opt_size = struct.unpack_from("<H", coff, 16)[0]
            opt = pe + 24

            magic_b = at(opt, 2)
            if len(magic_b) < 2:
                return []
            magic = struct.unpack_from("<H", magic_b, 0)[0]
            if magic == 0x20B:      # PE32+
                dd = 112
            elif magic == 0x10B:    # PE32
                dd = 96
            else:
                return []

            # Data directory 1 is the import table, 13 the delay-load one.
            # NumberOfRvaAndSizes sits just before the directories and says
            # how many there are; an image with fewer would have this read
            # land in the section table instead.
            want = 13 if delay else 1
            n_dirs = struct.unpack_from("<I", at(opt + dd - 4, 4) or b"\0" * 4, 0)[0]
            if n_dirs <= want:
                return []
            imp = at(opt + dd + want * 8, 4)
            if len(imp) < 4:
                return []
            import_rva = struct.unpack_from("<I", imp, 0)[0]
            if import_rva == 0:
                return []

            sec_raw = at(opt + opt_size, n_sections * 40)
            sections = []
            for i in range(min(n_sections, len(sec_raw) // 40)):
                vsize, vaddr, rawsize, rawptr = struct.unpack_from("<IIII", sec_raw, i * 40 + 8)
                sections.append((vaddr, max(vsize, rawsize), rawptr))

            def to_off(rva: int) -> int | None:
                for vaddr, vlen, rawptr in sections:
                    if vaddr <= rva < vaddr + vlen:
                        return rawptr + (rva - vaddr)
                return None

            desc = to_off(import_rva)
            if desc is None:
                return []

            # Import descriptors are 20-byte records, delay-load ones 32,
            # with the DLL name at a different offset; grab them in one read.
            step, name_at = (32, 4) if delay else (20, 12)
            table = at(desc, step * 1024)
            names: list[str] = []
            for i in range(len(table) // step):
                if delay:
                    attrs, name_rva = struct.unpack_from("<II", table, i * step)
                    first_thunk = name_rva
                    # Attributes bit 0 clear means the old linkers wrote
                    # virtual addresses here, not RVAs; those cannot be
                    # resolved without the image base, so they are skipped.
                    if name_rva and not (attrs & 1):
                        continue
                else:
                    name_rva, first_thunk = struct.unpack_from(
                        "<II", table, i * step + name_at)
                if name_rva == 0 and first_thunk == 0:
                    break
                n_off = to_off(name_rva)
                if n_off is None:
                    continue
                blob = at(n_off, 256)          # a DLL name is a short string
                end = blob.find(b"\0")
                if end > 0:
                    names.append(blob[:end].decode("ascii", "ignore").lower())
            return names
    except Exception:
        return []


# API label -> the proxy DLL name ReShade is installed as
API_PROXY = {
    "DX10": "dxgi.dll",
    "DX11": "dxgi.dll",
    "DX12": "dxgi.dll",
    "OpenGL": "opengl32.dll",
    "Vulkan": None,   # needs a system-wide layer registration
    "DX9": None,      # needs DXVK first
    "DX8": None,      # needs DXVK first (its d3d8.dll runs on its d3d9.dll)
}


def _fits(p: Path, bits: int | None) -> bool:
    """Could an executable of `bits` load this file at all?

    A folder can hold both builds of a game. Subnautica ships Subnautica.exe
    and Subnautica32.exe side by side, and the 64-bit build's runtimes
    labelled the 32-bit executable DX12 (#190). A 32-bit process cannot load
    a 64-bit DLL, so for a 32-bit exe only a 32-bit file is evidence.
    Unknown bitness keeps the old reading.
    """
    if bits != 32:
        return True
    try:
        return exe_bitness(p) == 32
    except PEError:
        return False


def _has_d3d12_agility_sdk(folder: Path, bits: int | None = None) -> bool:
    """A `D3D12/D3D12Core.dll` beside the exe: the Agility SDK, loaded at
    run time via SetD3D12SDKPath rather than a static import - so a game
    that only statically links d3d11.dll can still be a D3D12 title. Seen
    on Resident Evil Requiem, which ships DLSS Frame Generation and Ray
    Reconstruction (DX12-only NGX features) as further evidence.

    `bits` is the executable's: a file it could not load says nothing
    about it (#190)."""
    try:
        core = folder / "D3D12" / "D3D12Core.dll"
        if core.is_file() and _fits(core, bits):
            return True
        files = {f.name.lower(): f for f in folder.iterdir() if f.is_file()}
    except OSError:
        return False
    # The standalone route writes nvngx_dlssg.dll itself, and a DirectX 11
    # game it was installed into read as D3D12 on the next scan (#458, Mass
    # Effect Andromeda: the add-on's own log says api=D3D11). A file of ours
    # with the game's original backed up beside it is still the game's.
    ours = {n for n in _ours_in(folder)
            if n + ".dlss5-autopilot-backup" not in files}
    return any(n in files and n not in ours and _fits(files[n], bits)
               for n in ("nvngx_dlssg.dll", "nvngx_dlssd.dll"))


# Files that mean another DLSS/NGX tool is installed in the folder. The same
# file list as installer.other_ngx_hooks, kept here because installer imports
# pe. Narrower on add-ons on purpose: the installer warns about ANY foreign
# add-on (it hooks the same swap chain), but here a match throws away the
# game's own DLSS evidence, and a RenoDX HDR mod brings no NGX file - so only
# an add-on whose name says DLSS/NGX (a swapper's overlay, #250) counts.
_OUR_ADDONS = ("dlss5-feed.addon64", "dlss5-feed.addon32", "dlss5-bridge.addon64",
               "renodx-dlss5.addon64", "renodx-dlss.addon64", "nvngx.dll.addon64",
               "standalone-dlssnr.addon64", "rtx40mfg-ui.addon64",
               # the feeder's own 64-bit helper mode (1.18.0-beta)
               "dlss5-feed-helper.addon64",
               # the old bridge's name, which an install of ours may still hold
               "dlss5-dx11-bridge.addon64",
               # the amd route's DLSSNR-AMD add-on
               "dlssnr_amd.addon64", "dlssnr_amd.addon32",
               # the in-game probe every ReShade route installs (3.0)
               "dlss5-probe.addon64", "dlss5-probe.addon32")
# "dlss" covers dlssg/dlssd, "ngx" covers nvngx
_NGX_ADDON_WORDS = ("dlss", "ngx", "swapper")
_FOREIGN_NGX_FILES = ("optiscaler.ini", "nvngx.ini", "fakenvapi.ini", "dlss-enabler.dll",
                      "dlss-enabler-upscaler.dll", "nvngx-wrapper.dll",
                      "dlssg_to_fsr3_amd_is_better.dll", "dlssg_to_fsr3.ini",
                      "nvngx.dll_dlssnr.dll", "dlssg_sm86.ini", "nvngx_dlssnr.ini",
                      "gitc-uplift-helper64.exe", "uplift-helper64.exe")


def _foreign_ngx(names: set[str]) -> str:
    """The first file (lower-case) of another DLSS tool in the folder, or ""."""
    for n in sorted(names):
        if n in _FOREIGN_NGX_FILES:
            return n
        if n.endswith((".addon64", ".addon32")) and n not in _OUR_ADDONS \
                and any(w in n for w in _NGX_ADDON_WORDS):
            return n
    return ""


# ClarkCheekyKent/CheekyFoveatedDLSS (GPL-3.0, vetted CLEAN 2026-12-13,
# _research/FOVEATED-VETTING.md): foveated DLSS SR, and optionally its own
# DLSS-NR, hooked into the game's DLSS calls. Its default loader is a
# dxgi.dll with no version resource and no "ReShade" string, so nothing else
# here recognises it; the two strings below sit in both of its loaders
# (dxgi.dll and the alternative version.dll). Its dxgi.dll forwards through a
# dxgi2.dll beside it - the documented way to run another dxgi mod with it -
# so a ReShade dxgi2.dll there is a deliberate chain, not leftovers.
# Never taken as the game, never deleted or overwritten: named, and the
# install stops before its first write (refuse before the first write).
CHEEKY = "CheekyFoveatedDLSS"
CHEEKY_HOST = CHEEKY + "\\CheekyFoveatedDLSSHost.dll"
CHEEKY_INI = CHEEKY + "\\CheekyFoveatedDLSS.ini"
CHEEKY_MARKS = (b"CheekyHost_Start", b"CheekyBootstrap_Status")
CHEEKY_LOADERS = ("dxgi.dll", "version.dll")
CHEEKY_CHAIN = "dxgi2.dll"
# Its loaders are about 500 KB; anything far larger is not one.
CHEEKY_LOADER_MAX = 8 * 1024 * 1024
# The rest of its marks, in order of certainty: the loader's log, the
# Vulkan layer beside the exe, the pre-0.7.0 ReShade add-on, and the
# OptiScaler ASI package (OptiScaler's default plugins folder, inside our
# OptiScaler folder or beside a user's).
CHEEKY_OTHER = ("CheekyFoveatedDLSS-Loader.log", "CheekyVulkanLayer.dll",
                "CheekyFoveatedDLSS.addon64",
                "OptiScaler\\plugins\\CheekyFoveatedDLSS.asi",
                "plugins\\CheekyFoveatedDLSS.asi")
_CHEEKY_INI_MAX = 1024 * 1024


def _cheeky_loader(p: Path) -> bool:
    """Is this dxgi.dll / version.dll CheekyFoveatedDLSS's loader?"""
    try:
        if not p.is_file() or p.stat().st_size > CHEEKY_LOADER_MAX:
            return False
        data = p.read_bytes()
    except OSError:
        return False
    return any(m in data for m in CHEEKY_MARKS)


def cheeky_files(folder: Path) -> list[str]:
    """CheekyFoveatedDLSS's files in a game folder, most certain first, or []."""
    folder = Path(folder)
    out: list[str] = []
    for rel in (CHEEKY_HOST, CHEEKY_INI):
        if (folder / rel).is_file():
            out.append(rel)
    for n in CHEEKY_LOADERS:
        if _cheeky_loader(folder / n):
            out.append(n)
    for rel in CHEEKY_OTHER:
        if (folder / rel).is_file():
            out.append(rel)
    return out


def cheeky_keep(folder: Path) -> list[str]:
    """Files an install must neither overwrite nor delete: Cheeky's loaders,
    and the dxgi2.dll its dxgi.dll chains to."""
    folder = Path(folder)
    keep = [n for n in CHEEKY_LOADERS if _cheeky_loader(folder / n)]
    if "dxgi.dll" in keep and (folder / CHEEKY_CHAIN).is_file():
        keep.append(CHEEKY_CHAIN)
    return keep


def cheeky_nr(folder: Path) -> str:
    """"on" / "off" from its own ini's NrEnabled, "" when it does not say.

    The F8 overlay writes this file while the game runs (a foreign writer),
    so it is read as text, line by line, and anything odd is "".
    """
    p = Path(folder) / CHEEKY_INI
    try:
        if not p.is_file() or p.stat().st_size > _CHEEKY_INI_MAX:
            return ""
        text = p.read_bytes().decode("utf-8-sig", errors="replace")
    except OSError:
        return ""
    sect, val = "", ""
    for line in text.splitlines():
        t = line.strip()
        if t.startswith("[") and t.endswith("]"):
            sect = t[1:-1].strip().lower()
            continue
        if sect != CHEEKY.lower() or "=" not in t:
            continue
        k, v = t.split("=", 1)
        if k.strip().lower() == "nrenabled":
            val = "on" if v.strip().lower() in ("1", "true", "yes", "on") else "off"
    return val


def cheeky_warning(folder: Path) -> str:
    """One sentence for the folder-conflict list, or "" when it is not here."""
    files = cheeky_files(folder)
    if not files:
        return ""
    nr = cheeky_nr(folder)
    keep = cheeky_keep(folder)
    s = (f"CheekyFoveatedDLSS shares this folder ({', '.join(files[:3])}): it "
         f"hooks the game's own DLSS calls")
    if nr == "on":
        s += (", and its own NR is on (NrEnabled=1) - with a DLSS 5 route as "
              "well the frame gets two NR passes; switch one off (F8 in the "
              "game, or NrEnabled=0 in " + CHEEKY_INI + ")")
    elif nr == "":
        s += "; if its NR is switched on, a DLSS 5 route as well gives two NR passes"
    if keep:
        s += f". Its {' and '.join(keep)} stay as they are"
    return s + "."


def cheeky_refusal(folder: Path, names) -> str:
    """Why an install that writes or removes any of `names` (file names in
    the folder) must stop before its first write, or ""."""
    keep = {k.lower() for k in cheeky_keep(folder)}
    hit = [str(n) for n in names if str(n).lower() in keep]
    if not hit:
        return ""
    return (f"{hit[0]} in this folder belongs to CheekyFoveatedDLSS"
            + (" (chained behind its dxgi.dll)" if hit[0].lower() == CHEEKY_CHAIN else
               " (its loader)")
            + " - nothing was changed. Pick another proxy name for this route, "
              "or remove CheekyFoveatedDLSS first.")


def _ships_dlss(folder: Path, bits: int | None = None) -> str:
    """The name of a DLSS runtime the GAME shipped, or "".

    Evidence that a title is not what its imports say: NGX runs on D3D11,
    D3D12 and Vulkan and never on DirectX 9. Files our own install put there
    (nvngx_dlssnr.dll always; nvngx_dlss.dll on a 64-bit game, per the
    manifest) are excluded, or every DX9 game would be re-labelled the
    moment it was set up once.
    """
    try:
        names = {f.name.lower() for f in folder.iterdir() if f.is_file()}
    except OSError:
        return ""
    # Every ReShade route places nvngx_dlss.dll beside a 64-bit game too, so
    # what our own install manifest lists as written is not the game's.
    ours: set[str] = set()
    if "dlss5-autopilot.json" in names:
        try:
            import json
            man = json.loads((folder / "dlss5-autopilot.json")
                             .read_text(encoding="utf8"))
            ours = {str(f).replace("\\", "/").rsplit("/", 1)[-1].lower()
                    for f in man.get("files") or [] if isinstance(f, str)}
        except (OSError, ValueError, AttributeError):
            ours = set()
    # ...except a file whose original we backed up: the game shipped it, and
    # "does the game ship DLSS" is about the game, not the file on disk now.
    ours = {n for n in ours if n + ".dlss5-autopilot-backup" not in names}
    # Another DLSS tool in the folder (a swapper's overlay add-on, a wrapper,
    # OptiScaler put in by hand) brings NGX files of its own. Arkham Knight is
    # DirectX 11, and a swapper's nvngx_dlss.dll beside it read as "the game
    # ships DLSS" and sent it to a route that needs the game's DLSS call
    # (#250). With one of those present, the NGX files say nothing about the
    # game; only the Agility SDK below still does. What our own install wrote
    # is not another tool: the optiscaler route writes OptiScaler.ini and
    # nvngx.dll_dlssnr.dll, and counting them sent a game read as DX12 from
    # its DLSS files back to DX9 on the next scan ("reinstall - was DX12").
    if not _foreign_ngx(names - ours):
        for n in ("nvngx_dlss.dll", "nvngx_dlssg.dll", "nvngx_dlssd.dll"):
            if n in names and n not in ours and _fits(folder / n, bits):
                return n
    core = folder / "D3D12" / "D3D12Core.dll"
    if core.is_file() and _fits(core, bits):
        return "a D3D12 Agility SDK"
    return ""


def detect_api(path: Path) -> tuple[str, str]:
    """Return (api_label, reason) - see _detect_api.

    Direct3D 8 exists only as a 32-bit runtime: Windows ships no 64-bit
    d3d8.dll, so a 64-bit exe that names it does not draw with it, and
    reading it as DX8 sent a 64-bit game down the 32-bit DXVK path
    (gate 2.0.5)."""
    api, why = _detect_api(path)
    if api == "DX8":
        try:
            bits = exe_bitness(path)
        except PEError:
            bits = None
        if bits == 64:
            # "DirectX 8", the name the window and install() give it.
            return ("Unknown", f"{why} - but DirectX 8 is 32-bit only, and "
                               f"this exe is 64-bit")
    return api, why


def _detect_api(path: Path) -> tuple[str, str]:
    """Return (api_label, reason).

    Order matters. Many Unreal games run on DX12 yet statically link
    opengl32.dll for unrelated reasons (e.g. Hell is Us, Fatekeeper - both
    import dxgi.dll AND opengl32.dll). Checking OpenGL first would pick the
    wrong proxy DLL and break the game, so DXGI presence decides.

    Confusing DX11 with DX12 does not change which proxy DLL ReShade goes
    in as - dxgi.dll either way - but it does change which route gets
    recommended (native/upstream/optiscaler need DX12), so a D3D12 Agility
    SDK folder or DLSS Frame Generation/Ray Reconstruction promotes the
    label even without a static d3d12.dll import.
    """
    imports = pe_imports(path)
    has = lambda d: any(d in i for i in imports)
    # Every promotion below reads files beside the exe, and a folder holding
    # both builds of a game has the 64-bit build's runtimes next to the
    # 32-bit executable too (#190).
    try:
        bits = exe_bitness(path)
    except PEError:
        bits = None

    if has("d3d12.dll"):
        return "DX12", "imports d3d12.dll statically"
    if has("d3d11.dll"):
        if _has_d3d12_agility_sdk(path.parent, bits):
            return ("DX12", "imports d3d11.dll, but ships a D3D12 Agility SDK "
                            "or DLSS Frame Generation/Ray Reconstruction - "
                            "the real renderer is D3D12")
        plug = _unreal_dx12_plugin(path, bits)
        if plug:
            return ("DX12", f"imports d3d11.dll, but its Unreal plugins ship "
                            f"{plug} (DLSS Frame Generation/Ray Reconstruction "
                            f"run on D3D12 only) - the real renderer is D3D12")
        return "DX11", "imports d3d11.dll statically"
    if has("d3d10.dll") or has("d3d10_1.dll") or has("d3d10core.dll"):
        # DX10 is DXGI-based, so ReShade still installs as dxgi.dll. Only
        # the feeder reaches D3D10 (0.13.1+, through a private D3D11 relay
        # device) - and these games are rare.
        return "DX10", "imports d3d10.dll statically"
    # DXGI without d3d11/d3d12: API chosen at runtime, proxy is dxgi.dll anyway
    if has("dxgi.dll"):
        return "DX12", "imports dxgi.dll (DX11/DX12; proxy is dxgi.dll either way)"
    # Below here: no DXGI, so genuinely a non-DXGI API
    if has("vulkan-1.dll"):
        return "Vulkan", "imports vulkan-1.dll, no DXGI"
    if has("opengl32.dll"):
        engine = _engine_default(path)
        if engine:
            return engine
        return "OpenGL", "imports opengl32.dll, no DXGI"
    if has("d3d9.dll"):
        # A d3d9.dll in the import table is the weakest evidence in the whole
        # file. Engines keep it for a launcher, a video player, an old
        # settings dialog or a compatibility path long after they stopped
        # drawing with it: Red Dead Redemption 2 imports d3d9.dll and no DXGI
        # at all yet renders with D3D12 (issue #12), and Grand Theft Auto V
        # was read as a DirectX 9 game and sent to a route that has nothing
        # for it (issue #77 - which of the readings below rescues it has not
        # been checked on that executable). So every other kind of evidence
        # is asked first, and only a game with nothing else anywhere is
        # called DirectX 9.
        modern = _ships_dlss(path.parent, bits)
        if modern:
            return ("DX12", f"imports d3d9.dll, but ships {modern} - the "
                            f"renderer is D3D12 or Vulkan, not DirectX 9. "
                            f"If the game is set to Vulkan, pick that in "
                            f"the settings before installing")
        if _has_d3d12_agility_sdk(path.parent, bits):
            return ("DX12", "imports d3d9.dll, but ships a D3D12 Agility SDK "
                            "- the renderer is D3D12, not DirectX 9")
        # A delay-load is still a dependency the linker recorded; the loader
        # simply resolves it on first use. d3d11/d3d12 there means the game
        # draws with it. A bare dxgi.dll does not count: a DirectX 9 game
        # can use DXGI on its own just to enumerate displays.
        delayed = set(pe_imports(path, delay=True))
        for dll, api, label in (("d3d12.dll", "DX12", "Direct3D 12"),
                                ("d3d11.dll", "DX11", "Direct3D 11")):
            if dll in delayed:
                return (api, f"imports d3d9.dll, but delay-loads {dll} - the "
                             f"renderer is {label} and the d3d9 import is a "
                             f"leftover")
        # Last: what the file says about itself - but only the parts of it
        # that are records rather than text. _runtime_graphics ranks d3d11
        # above d3d9, and every executable here has "d3d9.dll" in its bytes
        # (the import table's own name string), so a game that merely
        # MENTIONS d3d11.dll - SDL2 carries that literal for its render
        # backend - would come back as D3D11 and be sent to a dxgi proxy it
        # never loads. A 32-bit game reaching here is DirectX 9 in every
        # case seen so far and has the most to lose from a wrong answer, so
        # it is left alone entirely.
        try:
            wide = exe_bitness(path) == 64
        except PEError:
            # Unreadable is not evidence of anything; a game that cannot be
            # parsed keeps the answer its import table already gave.
            wide = False
        if wide:
            name, where = _runtime_graphics(path)
            label = {"DX12": "Direct3D 12", "DX11": "Direct3D 11"}
            # "named in the exe" is a string; an engine's marker file or
            # another DLL's import table is a record. Only records count.
            strong = where != "named in the exe"
            if strong and name in ("d3d12.dll", "d3d11.dll"):
                api = _RUNTIME_API[name]
                return (api, f"imports d3d9.dll, but {name} is the one it "
                             f"loads at run time ({where}) - the renderer is "
                             f"{label[api]}, not DirectX 9")
            if strong and name in label:
                return (name, f"imports d3d9.dll, but {where} - the renderer "
                              f"is {label[name]}, not DirectX 9")
        return "DX9", "imports d3d9.dll, no DXGI"
    if has("d3d8.dll"):
        # Direct3D 8 is 32-bit only and older than every other API here, so
        # an executable that imports it and nothing newer draws with it.
        return "DX8", "imports d3d8.dll, no DXGI"
    if _has_d3d12_agility_sdk(path.parent, bits):
        return ("DX12", "no graphics DLL imported statically, but ships a "
                        "D3D12 Agility SDK or DLSS Frame Generation/Ray "
                        "Reconstruction - the real renderer is D3D12")
    # No static graphics import at all: the engine LoadLibrary()s its
    # renderer (Chrome Engine's Call of Juarez: Gunslinger names d3d9.dll in
    # the exe and imports nothing - issue #31). The name it will load is
    # still in the file, or in the engine DLL beside it.
    name, where = _runtime_graphics(path)
    if name:
        api = _RUNTIME_API.get(name, name)
        if name not in _RUNTIME_API:
            return api, where
        if api == "DX9" and _ships_dlss(path.parent, bits):
            api = "DX12"
        return api, f"loads {name} at run time ({where}); no static graphics import"
    return "Unknown", "graphics DLL loaded at runtime; assuming DX11/DX12 via dxgi.dll"


# Same priority as the static table above: DXGI evidence beats everything, a
# lone d3d9.dll is DirectX 9, and d3d8.dll counts only when nothing newer is
# named anywhere. It used to be missing here, so the one record an Unreal
# Engine 2 game carries - System\D3DDrv.dll imports d3d8.dll - was thrown
# away and POSTAL 2 was sent a dxgi.dll it never loads (#403).
_RUNTIME_API = {
    "d3d12.dll": "DX12", "d3d11.dll": "DX11", "d3d10.dll": "DX10",
    "dxgi.dll": "DX12", "vulkan-1.dll": "Vulkan", "opengl32.dll": "OpenGL",
    "d3d9.dll": "DX9", "d3d8.dll": "DX8",
}
_RUNTIME_SCAN_MAX = 512 * 1024 * 1024
# Files our own routes (or ReShade, DXVK, OptiScaler) drop beside a game;
# their imports say nothing about the game.
_NOT_THE_GAME = set(_RUNTIME_API) | {
    "reshade32.dll", "reshade64.dll", "reshade.dll", "d3d8.dll", "ddraw.dll",
    "dinput8.dll", "winmm.dll", "version.dll", "dbghelp.dll", "winhttp.dll",
    "wininet.dll", "d3dcompiler_47.dll",
    "nvngx_dlssnr.dll", "nvngx_dlss.dll", "nvngx_dlssd.dll", "nvngx_dlssg.dll",
    "_nvngx.dll", "nvngx-wrapper.dll", "remix_nvngx.dll",
    "optiscaler.dll", "dlss5-bridge.dll", "dlss-enabler.dll",
    "dlss-enabler-headless.dll", "rtx40mfgcore.dll",
    "sl.interposer.dll", "sl.common.dll", "sl.reflex.dll", "sl.dlss.dll",
    "sl.dlss_g.dll", "sl.dlss_d.dll", "sl.pcl.dll",
    "libxess.dll", "libxess_dx11.dll", "libxess_fg.dll", "libxell.dll",
    "amd_fidelityfx_dx12.dll", "amd_fidelityfx_vk.dll",
    "amd_fidelityfx_upscaler_dx12.dll", "amd_fidelityfx_framegeneration_dx12.dll",
    "amd_fidelityfx_loader_dx12.dll",
    "ffx_fsr2_api_x64.dll", "ffx_fsr2_api_dx12_x64.dll", "ffx_fsr2_api_vk_x64.dll",
    "ffx_fsr3upscaler_x64.dll", "ffx_backend_dx12_x64.dll", "ffx_backend_vk_x64.dll",
    # CheekyFoveatedDLSS (a foreign mod's files are never game evidence either)
    "cheekyvulkanlayer.dll", "cheekyfoveateddlsshost.dll", "cheekyfoveateddlssruntime.dll",
}
# Middleware that names every graphics API it instruments, whichever one the
# game uses. NVIDIA's Aftermath crash library names d3d12.dll and dxgi.dll in
# every build - Vulkan games and the Remix runtime included - and made
# Enshrouded, a Vulkan game, "DX12": OptiScaler went in as dxgi.dll and never
# loaded (#130). AMD's AGS and Epic's online services SDK do the same.
_NAMES_EVERY_API = {
    "gfsdk_aftermath_lib.x64.dll", "gfsdk_aftermath_lib.dll",
    "amd_ags_x64.dll", "amd_ags_x86.dll", "eossdk-win64-shipping.dll",
    "eossdk-win32-shipping.dll",
}


def _ours_in(folder: Path) -> set[str]:
    """Names the tool's own manifest in this folder says it wrote."""
    import json
    try:
        data = json.loads((folder / "dlss5-autopilot.json").read_text(encoding="utf8"))
        files = data.get("files") if isinstance(data, dict) else None
        return {str(f).replace("\\", "/").rsplit("/", 1)[-1].lower()
                for f in (files or []) if isinstance(f, str)}
    except (OSError, ValueError):
        return set()


def _names_in(path: Path) -> set[str]:
    """Which graphics DLL names the file mentions (ANSI or UTF-16)."""
    found: set[str] = set()
    needles = {n: (n.encode(), n.encode("utf-16-le")) for n in _RUNTIME_API}
    try:
        size = path.stat().st_size
        if size > _RUNTIME_SCAN_MAX:
            return found
        with open(path, "rb") as f:
            tail = b""
            while True:
                chunk = f.read(4 * 1024 * 1024)
                if not chunk:
                    break
                low = (tail + chunk).lower()
                for n, (a, u) in needles.items():
                    if n not in found and (a in low or u in low):
                        found.add(n)
                tail = chunk[-64:]
    except OSError:
        pass
    return found


# An engine module beside the exe that settles the renderer by itself. Unity
# names every backend it can drive (d3d11, d3d12, opengl32, vulkan-1) in
# UnityPlayer.dll and in older players in the exe, and picks Direct3D 11 on
# Windows unless the game is started with -force-glcore/-force-vulkan/
# -force-d3d12. Taking opengl32.dll from those strings put Cities: Skylines
# II, House Party and every other Unity game on the OpenGL route, where the
# game never loads opengl32.dll and ReShade never appears (issues #46-#48).
_ENGINE_DEFAULT = {
    "unityplayer.dll": ("DX11", "Unity player beside the exe - Direct3D 11 "
                                "on Windows unless the game is started with "
                                "-force-d3d12, -force-vulkan or -force-glcore"),
}
# How many of the largest DLLs beside the exe get their strings read when
# their import tables name no renderer either. An engine DLL of a few MB
# that LoadLibrary()s its backend is the usual case.
_RUNTIME_SIBLING_STRINGS = 6
_RUNTIME_SIBLING_MIN = 512 * 1024
_RUNTIME_SIBLING_MAX = 64 * 1024 * 1024
# Named by engines that can drive several backends, used by few: a lone
# mention in the exe is not yet the renderer.
_AMBIGUOUS = {"opengl32.dll", "vulkan-1.dll"}


# Unreal ships as <root>/<Project>/Binaries/Win64/<X>-Shipping.exe with the
# engine's own folder at <root>/Engine, and its shipping executables import
# no graphics DLL at all - the RHI is loaded at run time. What IS in the
# file is the string "opengl32.dll", from the OpenGL RHI its Windows builds
# have not used since 4.27, and that made the tool call an Unreal game an
# OpenGL one: ReShade would have gone in as opengl32.dll, which such a game
# never loads, and the report would have come back with no log at all.
# Found by detect_check on an installed UE5 game (WARDOGS).
_UNREAL_BIN = ("win64", "wingdk", "winarm64")


def agility_unmet(exe: Path) -> str:
    """Why no Direct3D 12 device can be made in this game's process, or "".

    The game exports D3D12SDKVersion/D3D12SDKPath, there is no D3D12Core.dll
    at that path, and Windows' own D3D12Core.dll is older than the version
    asked for (#1035, AoE3DE: 4 and ".\\" on Windows 10). Any doubt is "".
    """
    try:
        exe = Path(exe)
        st = exe.stat()
        key = (str(exe).lower(), st.st_mtime_ns, st.st_size)
    except OSError:
        return ""
    # preview asks on every redraw, on the Tk thread: read each exe once
    if key not in _AGILITY_SEEN:
        _AGILITY_SEEN[key] = _agility_unmet(exe)
    return _AGILITY_SEEN[key]


_AGILITY_SEEN: dict = {}


def _agility_unmet(exe: Path) -> str:
    try:
        ver, sdk = agility_export(exe)
        if not ver:
            return ""
        rel = (sdk or "").strip().strip("\\/") or "."
        if (exe.parent / rel / "D3D12Core.dll").is_file():
            return ""
        sysdir = Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32"
        have, _ = agility_export(sysdir / "D3D12Core.dll")
        if have is None or have >= ver:
            return ""
        return (f"{exe.name} asks Windows for the Direct3D 12 Agility SDK "
                f"version {ver} at '{sdk}', which it does not ship, and this "
                f"Windows has version {have}.")
    except Exception:
        return ""


def _unreal_dx12_plugin(exe: Path, bits: int | None = None) -> str:
    """nvngx_dlssg/dlssd.dll in NVIDIA's Unreal plugins, or "".

    Unreal keeps them under Engine/Plugins/Runtime/Nvidia/<plugin>/Binaries/
    ThirdParty/Win64, not beside the exe, so _has_d3d12_agility_sdk never saw
    them: Atomic Heart imports d3d11.dll, draws with D3D12, and got the bridge
    (#1014). Fixed paths only - no walk of the game folder."""
    if not _is_unreal(exe):
        return ""
    try:
        base = exe.parents[3] / "Engine" / "Plugins" / "Runtime" / "Nvidia"
        for plugin in ("Streamline", "DLSS", "StreamlineCore", "StreamlineDLSSG"):
            d = base / plugin / "Binaries" / "ThirdParty" / "Win64"
            for n in ("nvngx_dlssg.dll", "nvngx_dlssd.dll"):
                f = d / n
                if f.is_file() and _fits(f, bits):
                    return n
    except OSError:
        return ""
    return ""


def _is_unreal(exe: Path) -> bool:
    """The Unreal layout around this executable, by shape rather than name."""
    parents = exe.parents
    if len(parents) < 4:
        return False
    if parents[0].name.lower() not in _UNREAL_BIN:
        return False
    if parents[1].name.lower() != "binaries":
        return False
    try:
        return (parents[3] / "Engine").is_dir()
    except OSError:
        return False


# Unreal Engine 1 and 2 (Deus Ex, UT2004, POSTAL 2, Splinter Cell: Chaos
# Theory, SWAT 4, Killing Floor...) keep the executable in System\ beside
# Core.dll and Engine.dll, import no graphics DLL, and load the renderer the
# ini names: [Engine.Engine] RenderDevice=D3D9Drv.D3D9RenderDevice (Unreal 1
# spells it GameRenderDevice). The module's own import table says which
# Direct3D it is - D3DDrv.dll is Direct3D 8 in Unreal 2 and Direct3D 7
# (ddraw.dll) in Unreal 1, so the name alone does not settle it. POSTAL 2 got
# "Unknown" and a dxgi.dll it never loads (#403).
_CLASSIC_DEVICES = {
    "d3d9drv": "DX9", "d3d10drv": "DX10", "d3d11drv": "DX11",
    "opengldrv": "OpenGL", "xopengldrv": "OpenGL", "vulkandrv": "Vulkan",
}
_CLASSIC_INI_MAX = 4 * 1024 * 1024


def _classic_ini_device(folder: Path, stem: str) -> tuple[str, str]:
    """(render device module stem, "Key in ini") from the game's ini, or ("", "").

    The game rewrites this file on every run and players edit it by hand, so
    it is read as untrusted text: any encoding, a BOM or none, spaces around
    the '=', a quoted value, a comment after it.
    """
    for name in (f"{stem}.ini", "Default.ini"):
        p = folder / name
        try:
            if not p.is_file() or p.stat().st_size > _CLASSIC_INI_MAX:
                continue
            raw = p.read_bytes()
        except OSError:
            continue
        if raw[:2] in (b"\xff\xfe", b"\xfe\xff") or b"\x00" in raw[:256]:
            text = raw.decode("utf-16", "ignore")
        else:
            text = raw.decode("utf-8-sig", "ignore") if raw[:3] == b"\xef\xbb\xbf" \
                else raw.decode("latin-1")
        section, keys = "", {}
        for line in text.splitlines():
            s = line.strip()
            if s.startswith("[") and "]" in s:
                section = s[1:s.index("]")].strip().lower()
                continue
            if section != "engine.engine" or "=" not in s or s.startswith(";"):
                continue
            k, v = s.split("=", 1)
            v = v.split(";", 1)[0].strip().strip('"').strip()
            keys.setdefault(k.strip().lower(), v)
        for key in ("GameRenderDevice", "RenderDevice"):
            dev = keys.get(key.lower(), "").split(".", 1)[0].strip()
            if dev:
                return dev, f"{key} in {name}"
    return "", ""


def _classic_device_api(folder: Path, dev: str, names: dict[str, Path]) -> tuple[str, str]:
    """(api label, how it was read) for one render device module, or ("", "").

    "DX7" is returned for a ddraw.dll renderer; nothing here reaches it.
    """
    dll = names.get(dev.lower() + ".dll")
    if dll is not None and dll.is_file():
        imps = {i.rsplit("/", 1)[-1] for i in pe_imports(dll)}
        for n, api in _RUNTIME_API.items():
            if n in imps:
                return api, f"{dll.name} imports {n}"
        if "ddraw.dll" in imps:
            return "DX7", f"{dll.name} imports ddraw.dll"
    api = _CLASSIC_DEVICES.get(dev.lower(), "")
    return (api, f"{dev} is the {api} renderer") if api else ("", "")


def _unreal_classic(exe: Path, names: dict[str, Path]) -> tuple[str, str] | None:
    """(api, reason) for an Unreal Engine 1/2 game, or None."""
    folder = exe.parent
    if folder.name.lower() != "system" \
            or "core.dll" not in names or "engine.dll" not in names:
        return None
    dev, ini = _classic_ini_device(folder, exe.stem)
    tried = [(dev, f"{dev} as the {ini}")] if dev else []
    # No ini, or one naming a module that is not there: the modules present.
    tried += [(d, f"{d}.dll beside the exe, no ini naming a renderer")
              for d in ("D3D9Drv", "D3DDrv") if d.lower() + ".dll" in names]
    for dev, where in tried:
        api, how = _classic_device_api(folder, dev, names)
        if api == "DX7":
            return ("Unknown", f"an Unreal Engine 1 game on its Direct3D 7 "
                               f"renderer ({where}; {how}) - nothing here "
                               f"reaches Direct3D 7. Switch the game to its "
                               f"OpenGL or Direct3D 9 renderer, if it has one, "
                               f"and scan again")
        if api:
            return (api, f"an Unreal Engine 1/2 game ({where}; {how})")
    return None


def _engine_default(exe: Path, names: dict[str, Path] | None = None) -> tuple[str, str] | None:
    """(api, reason) when an engine module beside the exe settles it."""
    if names is None:
        try:
            names = {p.name.lower(): p for p in exe.parent.iterdir()
                     if p.suffix.lower() == ".dll"}
        except OSError:
            return None
    for n, hit in _ENGINE_DEFAULT.items():
        if n in names and names[n].is_file():
            return hit
    classic = _unreal_classic(exe, names)
    if classic:
        return classic
    ue3 = _unreal3_win32(exe)
    if ue3:
        return ue3
    if _is_unreal(exe):
        return ("DX12", "an Unreal Engine game (Binaries/Win64 beside the "
                        "engine's own folder) - Direct3D 12 or 11, and "
                        "ReShade goes in as dxgi.dll either way. The "
                        "opengl32 name such an executable carries is "
                        "Unreal's OpenGL RHI, which its Windows builds do "
                        "not use")
    return None


def _unreal3_win32(exe: Path) -> tuple[str, str] | None:
    """A 32-bit Unreal Engine 3 game: Direct3D 9 unless its config says 11.

    Its exe names d3d11.dll for the renderer it can switch to, and nothing
    else is imported statically, so the string alone made Life is Strange
    DX11 and the feed failed on ReShade's D3D9 backend (#479). The layout is
    <root>\\Binaries\\Win32\\<game>.exe beside a <Game>\\CookedPC* folder;
    AllowD3D11=True in that game's Config\\*Engine.ini keeps it D3D11.
    """
    parts = [p.lower() for p in exe.parts]
    if len(parts) < 4 or parts[-2] != "win32" or parts[-3] != "binaries":
        return None
    root = exe.parent.parent.parent
    try:
        dirs = [d for d in sorted(root.iterdir())[:60] if d.is_dir()]
        cooked = [d for d in dirs
                  if any(c.is_dir() and c.name.lower().startswith("cookedpc")
                         for c in sorted(d.iterdir())[:60])]
    except OSError:
        return None
    if not cooked:
        return None
    try:
        if exe_bitness(exe) != 32:
            return None
    except PEError:
        return None
    # The shipped defaults beside the game, and the player's own copy: UE3
    # writes the in-game DX11 choice under Documents\My Games\<studio or
    # game>\<Game>\Config (gate 2.0.6 - Arkham Origins style games).
    # The player's copy is read first and decides either way; a Documents
    # folder counts only when its studio/game folder is named like this
    # game's own folder - "UDKGame" is every UDK game's name (gate 2.0.6).
    docs = [Path.home() / "Documents", Path.home() / "OneDrive" / "Documents"]
    key = re.sub(r"[^a-z0-9]", "", root.name.lower())

    def _named_like_us(ini: Path) -> bool:
        owner = re.sub(r"[^a-z0-9]", "", ini.parent.parent.parent.name.lower())
        return bool(key and owner) and (owner in key or key in owner)

    for d in cooked:
        player: list[Path] = []
        for doc in docs:
            try:
                player += [p for p in (doc / "My Games").glob(f"*/{d.name}/Config/*Engine.ini")
                           if _named_like_us(p)][:10]
            except OSError:
                pass
        try:
            shipped = [p for p in (d / "Config").glob("*Engine.ini")][:10]
        except OSError:
            shipped = []
        for ini in player + shipped:
            try:
                text = ini.read_text(encoding="utf8", errors="replace")[:400_000]
            except OSError:
                continue
            said = re.search(r"(?im)^\s*AllowD3D11\s*=\s*(true|false)\b", text)
            if said and said.group(1).lower() == "true":
                return ("DX11", f"an Unreal Engine 3 game whose {ini.name} "
                                f"sets AllowD3D11=True")
            if said:
                break                   # its own False: the default below
    return ("DX9", "a 32-bit Unreal Engine 3 game (Binaries\\Win32 beside a "
                   "CookedPC folder) - it draws with Direct3D 9 unless its own "
                   "settings switch it to 11; the d3d11.dll its exe names is "
                   "that option")


def _runtime_graphics(exe: Path) -> tuple[str, str]:
    """(dll name, where it was seen) for a renderer loaded at run time.

    A known engine module beside the exe decides first. Then the exe's own
    strings: a Direct3D name there is taken as it stands (Call of Juarez:
    Gunslinger names d3d9.dll and nothing else - #31), because the DLLs
    beside a game mention renderers of their own (Bink, CEF, SDL name
    d3d11.dll) and must not overrule the game. Only when the exe names
    nothing, or nothing but opengl32.dll / vulkan-1.dll - which engines
    that can drive several backends name without using - are the DLLs
    beside it consulted: their import tables, then the strings of the
    largest of them, ranked in the static table's order so a Direct3D
    name outranks OpenGL or Vulkan. Proxy DLLs and the files our routes
    place are not consulted.
    """
    try:
        names = {p.name.lower(): p for p in exe.parent.iterdir()
                 if p.suffix.lower() == ".dll"}
    except OSError:
        names = {}
    engine = _engine_default(exe, names)
    if engine:
        return engine
    found = _names_in(exe)
    own = next((n for n in _RUNTIME_API if n in found), "")
    if own and own not in _AMBIGUOUS:
        return own, "named in the exe"
    seen: dict[str, str] = {}
    if own:
        seen[own] = "named in the exe"
    ours = _NOT_THE_GAME | _NAMES_EVERY_API | _ours_in(exe.parent)
    sibs = sorted((p for n, p in names.items() if n not in ours
                   and p.is_file()), key=lambda p: p.name.lower())[:60]
    for dll in sibs:
        for imp in pe_imports(dll):
            base = imp.rsplit("/", 1)[-1]
            if base in _RUNTIME_API:
                seen.setdefault(base, f"{dll.name} beside the exe imports it")

    def _size(p: Path) -> int:
        try:
            return p.stat().st_size
        except OSError:
            return 0
    big = sorted((p for p in sibs
                  if _RUNTIME_SIBLING_MIN <= _size(p) <= _RUNTIME_SIBLING_MAX),
                 key=lambda p: -_size(p))[:_RUNTIME_SIBLING_STRINGS]
    for dll in big:
        for n in _names_in(dll):
            seen.setdefault(n, f"named in {dll.name} beside the exe")
    for n in _RUNTIME_API:              # dict order is the priority order
        if n in seen:
            return n, seen[n]
    return "", ""


def looks_like_game(exe: Path) -> bool:
    low = exe.name.lower()
    return not any(p in low for p in _SKIP_PARTS)


# Directories never worth descending into: redistributables, anti-cheat,
# engine tooling.
_PRUNE_DIRS = {
    "_commonredist", "commonredist", "redist", "redistributable", "redistributables",
    "directx", "dotnet", "vcredist", "vc_redist", "easyanticheat", "easyanticheat_eos",
    "battleye", "punkbuster", "installers", "installer", "prerequisites", "prereq",
    "support", "docs", "manual", "soundtrack", "artbook", "extras", "dxsetup",
    "crashreportclient", "epicwebhelper", "thirdparty", "steamvr", "openvr",
    "__installer", "dotnetfx", "movies", "content", "data", "assets", "textures",
    "host64",
    # the amd route's runtime folder (about 3,000 files, one probe .exe)
    "dlssnr-amd",
    # the foveated route's folder (CheekyFoveatedDLSS host and runtime)
    "cheekyfoveateddlss",
}
_MAX_DEPTH = 5


# A scan must finish. The depth and the 400-executable cap below are not
# enough on their own: a tree can hold hundreds of thousands of directories
# with no .exe in any of them, and then neither limit ever fires. Reported on
# C:\XboxGames (an empty GameSave folder, and the Minecraft Launcher's
# runtime tree) where the scan stopped for minutes and eventually died.
_WALK_DIRS = 6000
_WALK_SECONDS = 6.0


def _walk_exes(folder: Path, max_depth: int = _MAX_DEPTH) -> list[Path]:
    """Walk the folder to a bounded depth collecting .exe files."""
    found: list[Path] = []
    base_depth = len(folder.parts)
    seen = 0
    deadline = time.monotonic() + _WALK_SECONDS
    for root, dirs, files in os.walk(folder, topdown=True):
        rp = Path(root)
        depth = len(rp.parts) - base_depth
        if depth >= max_depth:
            dirs[:] = []
        else:
            dirs[:] = [d for d in dirs if d.lower() not in _PRUNE_DIRS
                       and not d.startswith(".")]
        for f in files:
            if f.lower().endswith(".exe"):
                found.append(rp / f)
        seen += 1
        if len(found) > 400:      # don't get stuck in pathological trees
            break
        if seen >= _WALK_DIRS or (seen % 64 == 0
                                  and time.monotonic() > deadline):
            log.write(f"stopped looking for executables under {folder} after "
                      f"{seen} folders - too big to search", "warn")
            break
    return found


def _score(exe: Path, folder: Path) -> float:
    """Higher score = more likely to be the real game executable."""
    rel = str(exe.relative_to(folder)).lower().replace("\\", "/")
    stem = exe.stem.lower()
    s = 0.0

    # Unreal's "-Shipping" suffix is the strongest signal
    if stem.endswith("-shipping") or "shipping" in stem:
        s += 1000
    # Known binary directories
    if "/binaries/win64/" in rel or "/bin/win64/" in rel or rel.startswith("binaries/win64/"):
        s += 400
    elif "/binaries/win32/" in rel or "/bin/win32/" in rel:
        s += 300
    elif "/bin/" in rel or rel.startswith("bin/"):
        s += 200
    # Engine tooling is never the game itself
    if "/engine/binaries/" in rel or rel.startswith("engine/binaries/"):
        s -= 900
    # Executable name resembling the folder name
    fn = re.sub(r"[^a-z0-9]", "", folder.name.lower())
    sn = re.sub(r"[^a-z0-9]", "", stem)
    if fn and sn and (sn in fn or fn in sn):
        s += 350
    # An executable in the root is usually a good candidate
    if exe.parent == folder:
        s += 120
    # Helper program names
    if not looks_like_game(exe):
        s -= 1500
    # Size (log-ish, capped at a few hundred points)
    try:
        mb = exe.stat().st_size / (1024 * 1024)
        s += min(mb, 300) * 1.2
    except OSError:
        pass
    # Very deep = probably a helper
    s -= rel.count("/") * 15
    # Unity keeps the game's data in <exe name>_Data beside the player, and
    # nothing else has one. The player exe itself is small - under a
    # megabyte - so size alone ranked the launcher beside it higher (#152).
    try:
        if (exe.parent / f"{exe.stem}_Data").is_dir():
            s += 300
    except OSError:
        pass
    return s


_TRIAL = re.compile(r"[\s._-]*(trial|demo)$")
# "UBOAT Launcher.exe" beside "UBOAT.exe": the launcher is the settings box
# that starts the game, and ReShade in front of it hooks nothing (#152).
_LAUNCHER = re.compile(r"[\s._-]*launcher$")
# The marker a game puts on one of its two builds: Subnautica32, Game_x64,
# Game-Win32 (#190).
_BITS_MARK = re.compile(r"[\s._-]*(x86|x64|win32|win64|32|64)(bit)?$")

# A name that is a launcher whatever else is in the folder. #152's rule only
# demoted one whose stripped name had an exact sibling - "UBOAT Launcher" ->
# "UBOAT" - so GTAVLauncher.exe beside GTA5.exe kept its place and the whole
# install went in front of a process that draws nothing (#191). These are
# the shapes that start the game in a NEW process: whatever is put in front
# of them is loaded by the launcher and unloaded when it hands over.
_LAUNCHER_NAME = re.compile(
    r"launcher([\s._-]|$)"                     # GTAVLauncher, UBOAT Launcher
    r"|^launch([\s._-]|$)"                     # Launch, Launch Game
    r"|^start_protected_game$"                 # Easy Anti-Cheat's bootstrapper
    r"|^(eos|epic|ea|origin|uplay|ubisoft)[\s._-]?(launch|start)",
    re.I)


def launcher_like(exe: Path) -> bool:
    """Is this executable a launcher rather than the thing that draws?"""
    return bool(_LAUNCHER_NAME.search(Path(exe).stem))


def real_exe_for(exe: Path, candidates: list[Path] | None = None) -> Path | None:
    """The executable that actually renders, when `exe` is a launcher.

    None when `exe` does not look like a launcher, or when there is nothing
    better in the folder to name - a launcher-only folder (the game lives
    somewhere else entirely) must not be answered with a guess.
    """
    exe = Path(exe)
    if not launcher_like(exe):
        return None
    if candidates is None:
        root = exe.parent
        candidates = find_game_exes(root)
    better = [p for p in candidates
              if p != exe and not launcher_like(p) and looks_like_game(p)]
    return better[0] if better else None


def _source_layout(folder: Path) -> bool:
    """Valve's Source layout, by its two own marks: engine.dll under bin\\
    (32- or 64-bit) and a gameinfo.txt in one of the game folders beside it.

    Both, because bin\\engine.dll alone is a name other engines use too, and
    one of those may keep its real executable in bin\\ behind a small
    starter in the root.
    """
    try:
        if not any((folder / "bin" / sub / "engine.dll").is_file()
                   for sub in ("", "x64", "win64")):
            return False
        with os.scandir(folder) as it:
            return any(e.is_dir() and os.path.isfile(
                os.path.join(e.path, "gameinfo.txt")) for e in it)
    except OSError:
        return False


def find_game_exes(folder: Path) -> list[Path]:
    """Candidate game executables, most likely first."""
    folder = Path(folder)
    if not folder.is_dir():
        return []
    cands = _walk_exes(folder)
    if not cands:
        return []
    score = {p: _score(p, folder) for p in cands}
    # A trial or demo build beside the full game's executable matches the
    # folder name just as well and is often as large, so it won: Need for
    # Speed Heat opened on NeedForSpeedHeatTrial.exe (#131). Only when the
    # full one is right beside it - a demo-only install keeps its exe, and
    # the trial stays in the list for whoever plays it.
    stems = {(p.parent, p.stem.lower()) for p in cands}
    for p in cands:
        for pat in (_TRIAL, _LAUNCHER):
            base = pat.sub("", p.stem.lower())
            if base != p.stem.lower() and (p.parent, base) in stems:
                score[p] -= 600
    # And a launcher whose game is not named after it: GTAVLauncher.exe
    # beside GTA5.exe (#191). Only when something else here could be the
    # game - a folder holding nothing but a launcher still has to offer it,
    # or the game cannot be picked at all.
    if any(not launcher_like(p) for p in cands):
        for p in cands:
            if launcher_like(p):
                score[p] -= 600
    # Valve's Source layout: the game's executable sits in the root and is
    # tiny (hl2.exe is about 100 KB), and bin\ beside it holds engine.dll
    # together with the SDK's tools - elementviewer.exe, hlmv.exe,
    # hammer.exe - each of them megabytes. "/bin/" and size together ranked a
    # tool first: Half-Life 2: Episode Two was set up in front of
    # elementviewer.exe, which nobody starts (#669). A boost for the root
    # and no penalty for bin\, so a game that really does live in bin\
    # behind a small root launcher still wins on its name and size.
    if _source_layout(folder):
        for p in cands:
            if p.parent == folder and looks_like_game(p) \
                    and not launcher_like(p):
                score[p] += 500
    # Both builds of one game side by side: Subnautica.exe and
    # Subnautica32.exe score the same on name, folder and size, and the
    # 32-bit one was picked - the feeder went in front of an executable
    # nobody starts (#190). Names that differ only by a 32/64 marker, and
    # really are one 32-bit and one 64-bit file: the 32-bit one gives way.
    groups: dict = {}
    for p in cands:
        groups.setdefault((p.parent, _BITS_MARK.sub("", p.stem.lower())),
                          []).append(p)
    for grp in groups.values():
        if len(grp) < 2:
            continue
        bits = {}
        for p in grp:
            try:
                bits[p] = exe_bitness(p)
            except PEError:
                pass
        if 32 in bits.values() and 64 in bits.values():
            for p, b in bits.items():
                if b == 32:
                    # 400 and not 600: below -500 the file is dropped from
                    # the list altogether, and someone who really does play
                    # the 32-bit build could not pick it at all. Losing to
                    # its twin is the whole job here (gate 1.9.1).
                    score[p] -= 400
    scored = sorted(cands, key=lambda p: score[p], reverse=True)
    # Drop obvious helpers, but never return nothing if that is all there is.
    good = [p for p in scored if score[p] > -500]
    return good or scored


def resolve_target(target: Path) -> tuple[Path, list[Path]]:
    """The user may pass an .exe or a folder. Returns (chosen, all candidates)."""
    target = Path(target)
    if target.is_file() and target.suffix.lower() == ".exe":
        return target, [target]
    if target.is_dir():
        cands = find_game_exes(target)
        if not cands:
            raise PEError(f"No .exe found in {target}.")
        return cands[0], cands
    raise PEError(f"{target} not found.")



def agility_export(path, read_cap=64 << 20):
    """(D3D12SDKVersion, D3D12SDKPath) an exe exports, or (None, None).
    The D3D12 runtime reads these two exports from the process exe."""
    try:
        with open(path, "rb") as fh:
            b = fh.read(read_cap)
        pe = struct.unpack_from("<I", b, 0x3C)[0]
        if b[pe:pe + 4] != b"PE\0\0":
            return None, None
        nsec = struct.unpack_from("<H", b, pe + 6)[0]
        optsz = struct.unpack_from("<H", b, pe + 20)[0]
        opt = pe + 24
        magic = struct.unpack_from("<H", b, opt)[0]
        dd = opt + (112 if magic == 0x20B else 96)
        erva, esz = struct.unpack_from("<II", b, dd)
        if not erva:
            return None, None
        secs = [struct.unpack_from("<IIII", b, opt + optsz + i * 40 + 8)
                for i in range(nsec)]           # vsize, va, rawsize, rawptr
        def off(rva):
            for vs, va, rs, rp in secs:
                if va <= rva < va + max(vs, rs):
                    return rva - va + rp
            return None
        e = off(erva)
        n = struct.unpack_from("<I", b, e + 24)[0]
        funcs, names, ords = struct.unpack_from("<III", b, e + 28)
        ver = sdk = None
        for i in range(n):
            nm_off = off(struct.unpack_from("<I", b, off(names) + 4 * i)[0])
            nm = b[nm_off:b.index(b"\0", nm_off)]
            if nm not in (b"D3D12SDKVersion", b"D3D12SDKPath"):
                continue
            o = struct.unpack_from("<H", b, off(ords) + 2 * i)[0]
            rva = struct.unpack_from("<I", b, off(funcs) + 4 * o)[0]
            p = off(rva)
            if nm == b"D3D12SDKVersion":
                ver = struct.unpack_from("<I", b, p)[0]
            else:
                sdk = b[p:b.index(b"\0", p)].decode("ascii", "replace")
        return ver, sdk
    except (OSError, struct.error, ValueError, TypeError):
        return None, None

