r"""core/pe.py against the port: bitness, imports, the graphics API, which
executable in a folder is the game, Agility SDK exports.

The fixtures walk each rule's branches - Unreal 1/2/3, Unity, Source, the
d3d9 rescues, a manifest whose "files" is the wrong type, broken PE files,
UTF-16 inis, launchers, trial builds and 32/64-bit twins.
"""
from __future__ import annotations

import json
import struct
from pathlib import Path

from core import pe

from . import make_pe, touch


def fixtures(base: Path) -> list[Path]:
    """Folders that walk the rules. Returns the game folders built."""
    F: list[Path] = []
    MB = 1024 * 1024

    def game(name: str) -> Path:
        d = base / name
        d.mkdir(parents=True, exist_ok=True)
        F.append(d)
        return d

    # Unreal 4/5: the shipping exe imports nothing and names opengl32
    d = game("Wardogs")
    make_pe(d / "Wardogs" / "Binaries" / "Win64" / "Wardogs-Win64-Shipping.exe",
            blob=b"opengl32.dll\0d3d12.dll\0", pad=3 * MB)
    (d / "Engine" / "Binaries" / "Win64").mkdir(parents=True, exist_ok=True)
    make_pe(d / "Engine" / "Binaries" / "Win64" / "CrashReportClient.exe", pad=MB)
    make_pe(d / "Wardogs.exe", imports=["kernel32.dll"])

    # Unreal with d3d11 + NVIDIA's plugins shipping dlssg (#1014)
    d = game("AtomicHeart")
    make_pe(d / "AtomicHeart" / "Binaries" / "Win64" / "AtomicHeart-Win64-Shipping.exe",
            imports=["kernel32.dll", "d3d11.dll"])
    make_pe(d / "Engine" / "Plugins" / "Runtime" / "Nvidia" / "Streamline" / "Binaries"
            / "ThirdParty" / "Win64" / "nvngx_dlssg.dll")

    # Unity
    d = game("House Party")
    make_pe(d / "House Party.exe", imports=["kernel32.dll", "opengl32.dll"])
    make_pe(d / "UnityPlayer.dll", blob=b"d3d11.dll\0opengl32.dll\0vulkan-1.dll\0", pad=MB)
    (d / "House Party_Data").mkdir(exist_ok=True)
    make_pe(d / "UnityCrashHandler64.exe", pad=2 * MB)
    make_pe(d / "House Party Launcher.exe", pad=2 * MB)

    # Unreal 1/2 in System\, every ini shape
    for name, ini, enc, drv_imp in (
            ("Postal2", "[Engine.Engine]\r\nRenderDevice=D3DDrv.D3DRenderDevice\r\n", "latin-1", ["d3d8.dll"]),
            ("DeusEx", "[Engine.Engine]\nGameRenderDevice = \"D3D9Drv.D3D9RenderDevice\" ; comment\n", "utf-16", ["d3d9.dll"]),
            ("UT", "\ufeff[Engine.Engine]\nRenderDevice=OpenGLDrv.OpenGLRenderDevice\n", "utf-8", []),
            ("Unreal1", "[engine.engine]\nGameRenderDevice=D3DDrv.D3DRenderDevice\n", "latin-1", ["ddraw.dll"]),
            ("Missing", "[Engine.Engine]\nRenderDevice=NoSuchDrv.X\n", "latin-1", ["d3d9.dll"]),
            ("NoIni", None, None, ["d3d9.dll"]),
            ("Oddspace", "\x1c[Engine.Engine]\x85RenderDevice=D3D11Drv.X\n", "latin-1", []),
    ):
        d = game(name)
        sysd = d / "System"
        make_pe(sysd / f"{name}.exe", bits=32, imports=["kernel32.dll"])
        make_pe(sysd / "Core.dll", bits=32)
        make_pe(sysd / "Engine.dll", bits=32)
        make_pe(sysd / "D3DDrv.dll", bits=32, imports=drv_imp)
        make_pe(sysd / "D3D9Drv.dll", bits=32, imports=["d3d9.dll"])
        if ini is not None:
            raw = ini.encode(enc) if enc != "utf-16" else ini.encode("utf-16")
            if enc == "utf-8":
                raw = ini.encode("utf-8")
            touch(sysd / f"{name}.ini", raw)

    # Unreal 3, 32-bit, with and without AllowD3D11
    for name, val in (("LifeIsStrange", None), ("Batman", "True"), ("Batman2", "False")):
        d = game(name)
        make_pe(d / "Binaries" / "Win32" / f"{name}.exe", bits=32,
                imports=["kernel32.dll"], blob=b"d3d11.dll\0d3d9.dll\0")
        (d / f"{name}Game" / "CookedPCConsole").mkdir(parents=True, exist_ok=True)
        if val:
            touch(d / f"{name}Game" / "Config" / "DefaultEngine.ini",
                  f"[SystemSettings]\r\n  AllowD3D11={val}\r\n".encode())

    # Source
    d = game("Half-Life 2")
    make_pe(d / "hl2.exe", bits=32, imports=["kernel32.dll"])
    make_pe(d / "bin" / "engine.dll", bits=32)
    make_pe(d / "bin" / "hammer.exe", bits=32, pad=5 * MB)
    make_pe(d / "bin" / "elementviewer.exe", bits=32, pad=6 * MB)
    touch(d / "hl2" / "gameinfo.txt", b"x")

    # d3d9 and every rescue from it
    cases = {
        "D9Plain": {},
        "D9Dlss": {"nvngx_dlss.dll": "pe64"},
        "D9DlssOurs": {"nvngx_dlss.dll": "pe64", "dlss5-autopilot.json":
                       json.dumps({"files": ["C:\\x\\nvngx_dlss.dll"]})},
        "D9DlssOursBacked": {"nvngx_dlss.dll": "pe64",
                             "nvngx_dlss.dll.dlss5-autopilot-backup": "pe64",
                             "dlss5-autopilot.json": json.dumps({"files": ["nvngx_dlss.dll"]})},
        "D9FilesInt": {"nvngx_dlss.dll": "pe64", "dlss5-autopilot.json": '{"files": 5}'},
        "D9FilesZero": {"nvngx_dlss.dll": "pe64", "dlss5-autopilot.json": '{"files": 0}'},
        "D9FilesStr": {"nvngx_dlss.dll": "pe64", "dlss5-autopilot.json": '{"files": "nvngx"}'},
        "D9FilesDict": {"nvngx_dlss.dll": "pe64",
                        "dlss5-autopilot.json": '{"files": {"nvngx_dlss.dll": 1}}'},
        "D9ManList": {"nvngx_dlss.dll": "pe64", "dlss5-autopilot.json": '["nvngx_dlss.dll"]'},
        "D9ManBad": {"nvngx_dlss.dll": "pe64", "dlss5-autopilot.json": '{bad'},
        "D9ManBom": {"nvngx_dlss.dll": "pe64",
                     "dlss5-autopilot.json": "\ufeff" + json.dumps({"files": ["nvngx_dlss.dll"]})},
        "D9Opti": {"nvngx_dlss.dll": "pe64", "OptiScaler.ini": "x"},
        "D9Swapper": {"nvngx_dlss.dll": "pe64", "dlss-swapper.addon64": "x"},
        "D9OurAddon": {"nvngx_dlss.dll": "pe64", "dlss5-feed.addon64": "x"},
        "D9OurProbe": {"nvngx_dlss.dll": "pe64", "dlss5-probe.addon32": "x", "dlss5-probe.json": "{}"},
        "D9Agility": {"D3D12/D3D12Core.dll": "pe64"},
        "D9Agility32": {"D3D12/D3D12Core.dll": "pe32"},
        "D9Dlssg32": {"nvngx_dlssg.dll": "pe32"},
        "D9SibD3D12": {"render.dll": ("pe64", ["d3d12.dll"])},
        "D9SibAftermath": {"GFSDK_Aftermath_Lib.x64.dll": ("pe64", ["d3d12.dll"])},
        "D9SibStrings": {"engine.dll": ("pe64s", b"d3d11.dll")},
        "D9SibUtf16": {"engine.dll": ("pe64s", "vulkan-1.dll".encode("utf-16-le"))},
    }
    for name, files in cases.items():
        for bits in (64, 32):
            d = game(f"{name}_{bits}")
            make_pe(d / f"{name}.exe", bits=bits, imports=["kernel32.dll", "d3d9.dll"])
            for fn, kind in files.items():
                p = d / fn
                if kind == "pe64":
                    make_pe(p)
                elif kind == "pe32":
                    make_pe(p, bits=32)
                elif isinstance(kind, tuple) and kind[0] == "pe64":
                    make_pe(p, imports=kind[1])
                elif isinstance(kind, tuple):
                    make_pe(p, blob=kind[1], pad=MB)
                else:
                    touch(p, kind.encode("utf-8"))

    d = game("D9Delay")
    make_pe(d / "gta5.exe", imports=["d3d9.dll"], delay=["d3d11.dll"])
    d = game("D9DelayVA")
    make_pe(d / "old.exe", imports=["d3d9.dll"], delay=["d3d12.dll"], delay_va=True)

    # the other static imports
    for name, imps in (("D12", ["d3d12.dll"]), ("D11", ["d3d11.dll"]), ("D10", ["d3d10_1.dll"]),
                       ("Dxgi", ["dxgi.dll"]), ("Vk", ["vulkan-1.dll"]), ("Gl", ["opengl32.dll"]),
                       ("D8", ["d3d8.dll"]), ("Nothing", ["kernel32.dll"]),
                       ("Substr", ["myd3d11.dll"])):
        for bits in (64, 32):
            d = game(f"{name}_{bits}")
            make_pe(d / f"{name}.exe", bits=bits, imports=imps)
    d = game("D11Agility")
    make_pe(d / "re.exe", imports=["d3d11.dll"])
    make_pe(d / "D3D12" / "D3D12Core.dll")

    # run-time names only
    for name, blob in (("CoJ", b"d3d9.dll"), ("GlName", b"opengl32.dll"),
                       ("VkU16", "vulkan-1.dll".encode("utf-16-le")), ("Mixed", b"D3D11.DLL")):
        d = game(name)
        make_pe(d / f"{name}.exe", bits=32, imports=["kernel32.dll"], blob=blob)
    d = game("CoJDlss")
    make_pe(d / "coj.exe", imports=["kernel32.dll"], blob=b"d3d9.dll")
    make_pe(d / "nvngx_dlss.dll")

    # Agility SDK exports (#1035)
    d = game("AoE3")
    make_pe(d / "AoE3DE_s.exe", imports=["d3d12.dll"],
            exports={"D3D12SDKVersion": 9999, "D3D12SDKPath": ".\\"})
    d = game("AoE3Ok")
    make_pe(d / "game.exe", imports=["d3d12.dll"],
            exports={"D3D12SDKVersion": 9999, "D3D12SDKPath": ".\\D3D12\\"})
    make_pe(d / "D3D12" / "D3D12Core.dll")
    d = game("AgilityLow")
    make_pe(d / "game.exe", imports=["d3d12.dll"],
            exports={"D3D12SDKVersion": 1, "D3D12SDKPath": "x"})

    # picking the executable
    d = game("Need for Speed Heat")
    make_pe(d / "NeedForSpeedHeat.exe", pad=4 * MB)
    make_pe(d / "NeedForSpeedHeatTrial.exe", pad=5 * MB)
    d = game("UBOAT")
    make_pe(d / "UBOAT.exe")
    make_pe(d / "UBOAT Launcher.exe", pad=3 * MB)
    d = game("Grand Theft Auto V")
    make_pe(d / "GTA5.exe", pad=2 * MB)
    make_pe(d / "GTAVLauncher.exe", pad=3 * MB)
    make_pe(d / "PlayGTAV.exe")
    d = game("LauncherOnly")
    make_pe(d / "Launcher.exe")
    d = game("Subnautica")
    make_pe(d / "Subnautica.exe", imports=["d3d11.dll"])
    make_pe(d / "Subnautica32.exe", bits=32, imports=["d3d11.dll"])
    make_pe(d / "D3D12" / "D3D12Core.dll")
    d = game("Helpers")
    make_pe(d / "unins000.exe")
    make_pe(d / "setup.exe")
    make_pe(d / "host64" / "dlss5-feed-host.exe", bits=32)
    d = game("HelpersOnly")
    make_pe(d / "unins000.exe")
    d = game("Deep")
    make_pe(d / "a" / "b" / "c" / "d" / "e" / "deep.exe")
    make_pe(d / "a" / "b" / "c" / "d" / "four.exe")
    make_pe(d / ".hidden" / "hidden.exe")
    make_pe(d / "Redist" / "vc.exe")
    make_pe(d / "bin" / "win64" / "Deep.exe")
    d = game("Unicode \u00d6l\u00fcm")
    make_pe(d / "\u00d6L\u00dcM.exe", imports=["D3D11.DLL"])
    make_pe(d / "Bonus" / "HCEDigitalExtrasApp-Win64-Shipping.exe")
    d = game("Broken")
    touch(d / "notpe.exe", b"hello")
    touch(d / "short.exe", b"MZ")
    touch(d / "badlfanew.exe", b"MZ" + b"\0" * 58 + struct.pack("<I", 0x7FFFFFF0))
    raw = bytearray(make_pe(d / "trunc.exe", imports=["d3d11.dll"]).read_bytes())
    touch(d / "trunc.exe", bytes(raw[:0x300]))
    raw2 = bytearray(raw)
    struct.pack_into("<H", raw2, 0x40 + 4 + 2, 0xFFFF)        # 65535 sections
    touch(d / "manysec.exe", bytes(raw2))
    raw3 = bytearray(raw)
    struct.pack_into("<H", raw3, 0x40 + 4, 0x1C0)             # ARM machine
    touch(d / "arm.exe", bytes(raw3))
    raw4 = bytearray(raw)
    raw4[-0x200:] = b"\xff" * 0x200                            # no NUL anywhere
    touch(d / "nonul.exe", bytes(raw4))
    d = game("Empty")
    d = game("OnlyDirs")
    (d / "x" / "y").mkdir(parents=True, exist_ok=True)
    # the amd route: DLSSNR-AMD's NR Control probe under dlssnr-amd and its
    # add-on beside a DX11 game (own files are never game evidence)
    d = game("AmdRoute")
    make_pe(d / "Game.exe", imports=["kernel32.dll", "d3d11.dll"])
    make_pe(d / "dlssnr-amd" / "nr_present_probe.exe", imports=["kernel32.dll", "vulkan-1.dll"], pad=2 * MB)
    make_pe(d / "nr_present_probe.exe", imports=["kernel32.dll"], pad=2 * MB)
    make_pe(d / "dlssnr_amd.addon64", blob=b"nvngx_dlssnr.dll\0dlss\0", pad=MB)
    return F


# --------------------------------------------------------------------------


# --------------------------------------------------------------------------

def py_answer(req: dict):
    op, path = req["op"], req["path"]
    p = Path(path)
    try:
        if op == "bitness":
            return {"ok": pe.exe_bitness(p)}
        if op == "imports":
            return {"ok": pe.pe_imports(p)}
        if op == "imports_delay":
            return {"ok": pe.pe_imports(p, delay=True)}
        if op == "detect":
            return {"ok": list(pe.detect_api(p))}
        if op == "find":
            return {"ok": [str(x) for x in pe.find_game_exes(p)]}
        if op == "resolve":
            c, allc = pe.resolve_target(p)
            return {"ok": [str(c), [str(x) for x in allc]]}
        if op == "agility_export":
            return {"ok": list(pe.agility_export(p))}
        if op == "agility_unmet":
            pe._AGILITY_SEEN.clear()
            return {"ok": pe.agility_unmet(p)}
        if op == "file_version":
            return {"ok": pe.file_version(p)}
        if op == "launcher_like":
            return {"ok": pe.launcher_like(p)}
        if op == "looks_like_game":
            return {"ok": pe.looks_like_game(p)}
        if op == "real_exe_for":
            r = pe.real_exe_for(p)
            return {"ok": str(r) if r else None}
        if op == "cheeky":
            names = req.get("names") or []
            return {"ok": [pe.cheeky_files(p), pe.cheeky_keep(p), pe.cheeky_nr(p),
                           pe.cheeky_warning(p), pe.cheeky_refusal(p, names)]}
    except pe.PEError:
        return {"err": "PEError"}
    except TypeError:
        return {"err": "TypeError"}
    return {"err": f"unknown op {op}"}


FOLDER_OPS = ("find", "resolve")
EXE_OPS = ("bitness", "imports", "imports_delay", "detect", "agility_export",
           "agility_unmet", "launcher_like", "looks_like_game", "real_exe_for")
DLL_OPS = ("bitness", "imports", "imports_delay", "file_version")


def questions(folder: Path):
    for op in FOLDER_OPS:
        yield {"op": op, "path": str(folder)}
    try:
        exes = pe.find_game_exes(folder)[:6]
    except Exception:
        exes = []
    # helpers and launchers too, not just the winners
    try:
        extra = [p for p in folder.iterdir() if p.suffix.lower() == ".exe"]
    except OSError:
        extra = []
    for exe in dict.fromkeys(exes + extra[:10]):
        for op in EXE_OPS:
            yield {"op": op, "path": str(exe)}
        try:
            dlls = sorted(p for p in exe.parent.iterdir()
                          if p.suffix.lower() == ".dll")[:12]
        except OSError:
            dlls = []
        for dll in dlls:
            for op in DLL_OPS:
                yield {"op": op, "path": str(dll)}


LOADER = b"MZ" + b"\0" * 200 + b"CheekyHost_Start\0CheekyBootstrap_Status\0" + b"\0" * 100
NAMES = [[], ["dxgi.dll"], ["DXGI2.DLL"], ["version.dll", "dxgi.dll"], ["d3d11.dll"], ["Version.dll"]]


def cheeky_fixtures(base: Path) -> list[Path]:
    """CheekyFoveatedDLSS in every shape the vetting lists, and look-alikes."""
    out = []

    def mk(name, files):
        d = base / "cheeky" / name
        d.mkdir(parents=True, exist_ok=True)
        for rel, data in files.items():
            f = d / rel
            if data is None:
                f.mkdir(parents=True, exist_ok=True)
                continue
            f.parent.mkdir(parents=True, exist_ok=True)
            f.write_bytes(data if isinstance(data, bytes) else data.encode("utf8"))
        out.append(d)
    host = "CheekyFoveatedDLSS/CheekyFoveatedDLSSHost.dll"
    ini = "CheekyFoveatedDLSS/CheekyFoveatedDLSS.ini"
    mk("none", {"dxgi.dll": b"MZ ReShade", "version.dll": b"MZ"})
    mk("standalone", {"dxgi.dll": LOADER, host: b"MZ", ini: "[CheekyFoveatedDLSS]\nSchemaVersion=1\nNrEnabled=1\n",
                      "CheekyVulkanLayer.dll": b"MZ", "CheekyFoveatedDLSS-Loader.log": "x"})
    mk("chain", {"dxgi.dll": LOADER, "dxgi2.dll": b"MZ ReShade", host: b"MZ",
                 ini: "\ufeff[cheekyfoveateddlss]\r\n  NrEnabled = 0 \r\n"})
    mk("version", {"version.dll": LOADER, "dxgi.dll": b"MZ ReShade", "dxgi2.dll": b"MZ"})
    mk("both", {"version.dll": LOADER, "dxgi.dll": LOADER})
    mk("onemark", {"dxgi.dll": b"MZ CheekyBootstrap_Status", "dxgi2.dll": b"x"})
    mk("halfmark", {"dxgi.dll": b"MZ CheekyHost_Star", "version.dll": b"cheekyhost_start"})
    mk("big", {"dxgi.dll": LOADER + b"\0" * (8 * 1024 * 1024)})
    mk("dirs", {"dxgi.dll": None, "dxgi2.dll": None, host: None, "CheekyVulkanLayer.dll": None})
    mk("asi", {"OptiScaler/plugins/CheekyFoveatedDLSS.asi": b"MZ", "OptiScaler.ini": "x",
               "plugins/CheekyFoveatedDLSS.asi": b"MZ", "CheekyFoveatedDLSS.addon64": b"MZ"})
    mk("inis", {ini: "[Other]\nNrEnabled=1\n[CheekyFoveatedDLSS]\nnrenabled=TRUE\nNrEnabled=yes\n"})
    mk("ini_off", {ini: "[ CheekyFoveatedDLSS ]\nNrEnabled=2\n"})
    mk("ini_none", {ini: "[CheekyFoveatedDLSS]\nEnabled=1\nNrEnabledX=1\n=1\nNrEnabled\n"})
    mk("ini_bytes", {ini: b"[CheekyFoveatedDLSS]\nNrEnabled=1\xff\n\xfe\xff"})
    mk("ini_u16", {ini: "[CheekyFoveatedDLSS]\nNrEnabled=1\n".encode("utf-16")})
    mk("ini_last", {ini: "[CheekyFoveatedDLSS]\nNrEnabled=0\nNrEnabled=on\n[x]\nNrEnabled=0\n"})
    mk("ini_ws", {ini: "[CheekyFoveatedDLSS]\x1cNrEnabled=1\u2028\u00a0NrEnabled\u3000=\u3000ON\u2029"})
    mk("ini_dir", {ini: None, "dxgi.dll": LOADER})
    mk("ini_huge", {ini: "[CheekyFoveatedDLSS]\nNrEnabled=1\n" + ";" * (1024 * 1024)})
    mk("ini_brackets", {ini: "[]\n[\nNrEnabled=1\n[CheekyFoveatedDLSS]x\nNrEnabled=1\n"})
    mk("unicode\u00e7", {"dxgi.dll": LOADER, host: b"MZ"})
    return out


def requests(base: Path, games: list[Path]):
    for folder in fixtures(base) + list(games):
        yield from questions(folder)
    for folder in cheeky_fixtures(base) + list(games) + [base / "cheeky" / "missing"]:
        for names in NAMES:
            yield {"op": "cheeky", "path": str(folder), "names": names}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
import pathlib  # noqa: E402

_read_text = pathlib.Path.read_text


def _rt_fixed(self, *a, **kw):
    """pe-files: our install record read with a "files" that is not a list
    as no list (core/ iterated a string/dict and raised on a number)."""
    t = _read_text(self, *a, **kw)
    if self.name.lower() != "dlss5-autopilot.json":
        return t
    try:
        data = json.loads(t)
    except (ValueError, RecursionError):
        return t
    if isinstance(data, dict) and "files" in data and not isinstance(data["files"], list):
        data["files"] = []
        return json.dumps(data)
    return t


def py_fixed(req):
    if req.get("op") not in ("detect", "resolve", "find"):
        return None
    pathlib.Path.read_text = _rt_fixed
    try:
        return {"id": "pe-files", "ans": py_answer(req)}
    finally:
        pathlib.Path.read_text = _read_text


def FIXED(base):
    d = base / "fixpe"
    make_pe(d / "G.exe", imports=["kernel32.dll", "d3d9.dll"])
    make_pe(d / "nvngx_dlss.dll")
    touch(d / "dlss5-autopilot.json", '{"files": 5}')
    return [{"id": "pe-files", "req": {"op": "detect", "path": str(d / "G.exe")},
             "py": {"err": "TypeError"},
             "rs": {"ok": ["DX12", "imports d3d9.dll, but ships nvngx_dlss.dll - the renderer is D3D12 or "
                                   "Vulkan, not DirectX 9. If the game is set to Vulkan, pick that in the "
                                   "settings before installing"]}}]
