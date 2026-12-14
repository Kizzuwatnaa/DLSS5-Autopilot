r"""core/dlss.py against the port: the route recommendation (detect) over
every api/bitness/card/driver/shared-results combination that changes it,
the bounded walk (skip list, #119 runtime homes, depth, six-match and
6000-folder budgets, dot folders, junctions, the install folder), the
walk cache, _ours/_theirs over every shape of install record, fit,
driver_warning, quirks and the route tables - on fixtures and on this
machine's games.
"""
from __future__ import annotations

import dataclasses
import json
import os
import subprocess
from pathlib import Path

from core import dlss

from . import touch

APIS = ["DX8", "DX9", "DX10", "DX11", "DX12", "Vulkan", "OpenGL", "UNKNOWN", "", None, "dx12", "?"]
BITS = [64, 32, 0, None]
SMS = [None, 0, 61, 75, 86, 89, 120, -5]
DRIVERS = [None, "", "616.56", "616.64", "617.14", "475.14", "abc", "616.64.1"]


def _exe(req):
    e = req.get("exe")
    if e is None:
        return None
    return e if req.get("exe_kind") == "str" else Path(e)


def _p(x):
    return Path(x) if x is not None else None


def _answer(req):
    op = req["op"]
    if op == "consts":
        return {
            "ALL_ROUTES": dlss.ALL_ROUTES, "NEVER_AUTO": dlss.NEVER_AUTO, "STREAMLINE": dlss.STREAMLINE,
            "OWN_RUNTIME": dlss.OWN_RUNTIME, "DLSS_FILES": dlss.DLSS_FILES,
            "SKIP_DIRS": sorted(dlss._SKIP_DIRS), "RUNTIME_HOMES": sorted(dlss._RUNTIME_HOMES),
            "WALK": [dlss._WALK_DEPTH, dlss._WALK_DIRS, dlss._WALK_SECONDS],
            "FSR_FILES": dlss.FSR_FILES, "XESS_FILES": dlss.XESS_FILES, "UPSCALER_FILES": dlss.UPSCALER_FILES,
            "UPSCALER_NAMES": list(dlss.UPSCALER_NAMES.items()), "UPSCALER_SKIP": dlss._UPSCALER_SKIP,
            "DLSS5_MARKERS": dlss.DLSS5_MARKERS, "DLSSD_NAME": dlss.DLSSD_NAME, "DLSSG_NAME": dlss.DLSSG_NAME,
            "LABELS": list(dlss.LABELS.items()), "BLURB": list(dlss.BLURB.items()),
            "QUIRKS": list(dlss.QUIRKS.items()),
            "CONFLICTS": [[r, [list(x) for x in v]] for r, v in dlss.CONFLICTS.items()],
            "NGX_ROUTES": dlss._NGX_ROUTES, "RENODX_ROUTES": dlss._RENODX_ROUTES,
            "DRIVER_KNOWN_GOOD": dlss._DRIVER_KNOWN_GOOD,
            "NR": [dlss.NR_PLUGIN, dlss.NR_RUNTIME], "UNREAL_SL_HOME": dlss.UNREAL_SL_HOME,
            "NR_MOD_MARKS": dlss._NR_MOD_MARKS,
            "NR_TEXT": [dlss.BUILT_IN_NR_NOTE, dlss.BUILT_IN_NR_OLD_CARD, dlss.BUILT_IN_NR_CONFIRM],
        }
    if op == "detect":
        shared = json.loads(req["shared"]) if req.get("shared") is not None else None
        from core import gpu
        real = gpu._adapters
        if req.get("adapters") is not None:
            gpu._adapters = lambda: list(req["adapters"])
        try:
            s = dlss.detect(Path(req["install_dir"]), Path(req["folder"]), req.get("api"), req.get("bitness"),
                            req.get("sm"), driver=req.get("driver"), shared=shared, exe=_exe(req))
        finally:
            gpu._adapters = real
        return dataclasses.asdict(s)
    if op == "detect_routes":
        return dataclasses.asdict(dlss._detect_routes(Path(req["install_dir"]), Path(req["folder"]),
                                                      req.get("api"), req.get("bitness")))
    if op == "fit":
        return list(dlss.fit(req["route"], req.get("api"), req["native"], req.get("sm"), req.get("upscaler", "")))
    if op == "uplift_fits":
        return dlss.uplift_fits(req.get("api"), req.get("bitness"))
    if op == "standalone_fits":
        return dlss.standalone_fits(req.get("api"), req.get("bitness"))
    if op == "driver_warning":
        return dlss.driver_warning(req["route"], req.get("driver"), req.get("offered"))
    if op == "quirks":
        return list(dlss.quirks(_exe(req), req.get("api")))
    if op == "upscaler_kind":
        return dlss.upscaler_kind(req["evidence"])
    if op == "ours":
        return dlss._ours(Path(req["folder"]), req["name"])
    if op == "theirs":
        return dlss._theirs(Path(req["folder"]), req["name"])
    if op == "install_here":
        return dlss._dlss5_install_here(Path(req["folder"]))
    if op == "holds_runtime":
        return dlss._holds_runtime(Path(req["path"]))
    if op == "find":
        names = tuple(req["names"]) if req.get("names") is not None else dlss.DLSS_FILES
        return dlss.find_dlss_files(Path(req["folder"]), skip_dir=_p(req.get("skip")), names=names,
                                    extra_skip=tuple(req.get("extra_skip") or ()))
    if op == "find_upscaler":
        return dlss.find_upscaler_files(Path(req["folder"]), skip_dir=_p(req.get("skip")))
    if op == "built_in_nr":
        return dlss.built_in_nr(Path(req["install_dir"]), Path(req["folder"]), req.get("evidence"))
    if op == "built_in_nr_note":
        return dlss.built_in_nr_note(req.get("sm"))
    if op == "walk_key":
        return dlss._walk_key(Path(req["path"]))
    if op == "script":
        dlss.forget_walk()
        out = []
        for st in req["steps"]:
            do = st["do"]
            if do == "walked":
                names = tuple(st["names"]) if st.get("names") is not None else dlss.DLSS_FILES
                out.append(dlss.walked(Path(st["folder"]), _p(st.get("skip")), names))
            elif do == "forget":
                out.append(dlss.forget_walk(_p(st.get("folder"))))
            elif do == "touch":
                touch(Path(st["path"]), b"x")
                out.append(None)
            elif do == "rm":
                Path(st["path"]).unlink(missing_ok=True)
                out.append(None)
            elif do == "keys":
                out.append([[k[0], k[1], list(k[2])] for k in dlss._WALK_CACHE])
        return out
    raise KeyError(op)


def py_answer(req: dict):
    try:
        return {"ok": _answer(req)}
    except Exception as e:      # an uncaught exception is an answer too
        return {"err": type(e).__name__}


# ------------------------------------------------------------------ fixtures

MAN = "dlss5-autopilot.json"
BAK = ".dlss5-autopilot-backup"


def _junction(link: Path, target: Path) -> bool:
    try:
        r = subprocess.run(["cmd", "/c", "mklink", "/J", str(link), str(target)],
                           capture_output=True, text=True)
        return r.returncode == 0
    except OSError:
        return False


def _symlink(link: Path, target: Path) -> bool:
    try:
        os.symlink(target, link, target_is_directory=True)
        return True
    except OSError:
        return False


def fixtures(base: Path) -> dict[str, tuple[Path, Path]]:
    """name -> (install_dir, folder)"""
    F: dict[str, tuple[Path, Path]] = {}

    def game(name, sub=""):
        d = base / name
        d.mkdir(parents=True, exist_ok=True)
        inst = d / sub if sub else d
        inst.mkdir(parents=True, exist_ok=True)
        F[name] = (inst, d)
        return inst, d

    game("Empty")
    i, d = game("Unreal", "Game/Binaries/Win64")
    touch(i / "sl.interposer.dll")
    pl = d / "Engine/Plugins/Runtime/Nvidia/DLSS/Binaries/ThirdParty/Win64"
    for n in ("nvngx_dlss.dll", "nvngx_dlssd.dll", "nvngx_dlssg.dll"):
        touch(pl / n)
    i, d = game("UnrealNoRR", "Game/Binaries/Win64")
    touch(i / "sl.interposer.dll")
    touch(d / "Engine/Plugins/Streamline/sl.dlss.dll")
    i, d = game("NvBeside")
    touch(d / "nvngx_dlss.dll")
    touch(d / "bin/x64/nvngx_dlssd.dll")
    i, d = game("NvBesideRR")
    touch(d / "nvngx_dlss.dll")
    touch(d / "nvngx_dlssd.dll")
    touch(d / "deep/nvngx_dlssg.dll")
    i, d = game("NvOursRecord")
    touch(d / "nvngx_dlss.dll")
    touch(d / MAN, json.dumps({"files": ["nvngx_dlss.dll", "dxgi.dll"]}))
    i, d = game("NvOursMarker")
    touch(d / "nvngx_dlss.dll")
    touch(d / "dlss5-feed.addon64")
    i, d = game("NvOursHost")
    touch(d / "nvngx_dlss.dll")
    (d / "host64").mkdir()
    i, d = game("NvSwapped")
    touch(d / "nvngx_dlss.dll")
    touch(d / ("nvngx_dlss.dll" + BAK))
    touch(d / "nvngx_dlssd.dll")
    touch(d / ("nvngx_dlssd.dll" + BAK))
    touch(d / MAN, json.dumps({"files": ["nvngx_dlss.dll", "nvngx_dlssd.dll"]}))
    i, d = game("DlssgOurs")
    touch(d / "nvngx_dlssg.dll")
    touch(d / MAN, json.dumps({"files": ["nvngx_dlssg.dll"]}))
    # every shape of install record
    for tag, body in (("Bom", "\ufeff" + json.dumps({"files": ["nvngx_dlss.dll"]})),
                      ("Utf16", None), ("List", '["nvngx_dlss.dll"]'),
                      ("FilesSub", '{"files": "xxnvngx_dlss.dllxx"}'), ("FilesStr", '{"files": "nope"}'),
                      ("FilesDict", '{"files": {"nvngx_dlss.dll": 1}}'), ("FilesInt", '{"files": 5}'),
                      ("FilesNull", '{"files": null}'), ("NoFiles", '{"other": 1}'),
                      ("Deep", "[" * 5000 + "]" * 5000), ("Bad", b"\xff\xfe{"), ("Empty", ""),
                      ("Trunc", '{"files": ["nvngx_dl'), ("Case", '{"files": ["NVNGX_DLSS.DLL"]}'),
                      ("Dup", '{"files": [], "files": ["nvngx_dlss.dll"]}'),
                      ("Huge", json.dumps({"files": ["x%d" % k for k in range(20000)] + ["nvngx_dlss.dll"]})),
                      ("Uni", '{"files": ["nvngx_dlss.dll", "\\u00f6\\udc80"]}')):
        i, d = game("Man" + tag)
        touch(d / "nvngx_dlss.dll")
        if tag == "Utf16":
            touch(d / MAN, json.dumps({"files": ["nvngx_dlss.dll"]}).encode("utf-16"))
        else:
            touch(d / MAN, body)
    i, d = game("ManIsDir")
    touch(d / "nvngx_dlss.dll")
    (d / MAN).mkdir()
    i, d = game("DllIsDir")
    (d / "nvngx_dlss.dll").mkdir()
    (d / "sl.interposer.dll").mkdir()
    i, d = game("OwnRuntime")
    for n in dlss.OWN_RUNTIME:
        touch(d / n)
    i, d = game("Streamline")
    for n in dlss.STREAMLINE:
        touch(d / n)
    # the skip list, and #119's runtime homes under a skipped folder
    i, d = game("DataStreamline")
    touch(d / "data/streamline/sl.interposer.dll")
    touch(d / "data/streamline/deeper/nvngx_dlss.dll")
    touch(d / "data/other/nvngx_dlss.dll")
    i, d = game("ContentSkipped")
    touch(d / "Content/x/nvngx_dlss.dll")
    touch(d / "Content/Paks/nvngx_dlss.dll")
    touch(d / "Saved/Logs/nvngx_dlss.dll")
    i, d = game("ContentBinaries")
    touch(d / "Content/Binaries/nvngx_dlss.dll")
    touch(d / "Content/Binaries/Win64/nvngx_dlssd.dll")
    touch(d / "Content/Other/nvngx_dlss.dll")
    i, d = game("DotDirs")
    touch(d / ".git/nvngx_dlss.dll")
    touch(d / ".hidden/x/sl.dlss.dll")
    i, d = game("Depth")
    p = d
    for k in range(12):
        p = p / f"l{k}"
        touch(p / ("nvngx_dlss.dll" if k in (7, 8, 9, 10) else "x.txt"))
    i, d = game("Many")
    for k in range(4):
        touch(d / f"a{k}" / "nvngx_dlss.dll")
        touch(d / f"a{k}" / "sl.dlss.dll")
    touch(d / "z" / "nvngx_dlssd.dll")
    i, d = game("SkipDir", "bin")
    touch(i / "nvngx_dlss.dll")
    touch(i / "sub/nvngx_dlssd.dll")
    touch(d / "other/nvngx_dlssg.dll")
    i, d = game("SkipDirOurs", "bin")
    touch(i / "nvngx_dlss.dll")
    touch(i / "dlss5-feed.addon64")
    touch(d / "Engine/nvngx_dlssd.dll")
    i, d = game("Unicode \u00f6\u4e2d", "Bin\u00e9")
    touch(d / "Sp\u00eel/NVNGX_DLSS.DLL")
    touch(i / "LibXeSS.dll")
    # junction and symlink: os.walk enters a junction, not a symlink
    i, d = game("Links")
    tgt = base / "_linktarget"
    touch(tgt / "nvngx_dlss.dll")
    _junction(d / "junc", tgt)
    tgt2 = base / "_linktarget2"
    touch(tgt2 / "sl.dlss.dll")
    _symlink(d / "sym", tgt2)
    # upscalers
    i, d = game("FsrBeside")
    touch(d / "ffx_fsr2_api_x64.dll")
    i, d = game("XessDeep", "Binaries/Win64")
    touch(d / "Engine/Plugins/XeSS/libxess.dll")
    i, d = game("FsrXess")
    touch(d / "libxess.dll")
    touch(d / "amd_fidelityfx_dx12.dll")
    i, d = game("OptiBundled")
    touch(d / "OptiScaler/libxess.dll")
    touch(d / "Licenses/amd_fidelityfx_dx12.dll")
    touch(d / "OptiScaler.ini")
    i, d = game("OptiBundledDeep")
    touch(d / "OptiScaler/libxess.dll")
    touch(d / "Plugins/x/libxess_dx11.dll")
    i, d = game("FsrOurs")
    touch(d / "ffx_fsr3_x64.dll")
    touch(d / MAN, json.dumps({"files": ["ffx_fsr3_x64.dll"]}))
    i, d = game("FsrOursMarker")
    touch(d / "ffx_fsr3_x64.dll")
    touch(d / "dlss5-feed.cfg")
    i, d = game("FsrBacked")
    touch(d / "libxess_fg.dll")
    touch(d / ("libxess_fg.dll" + BAK))
    i, d = game("FsrAndDlss")
    touch(d / "ffx_fsr2_api_x64.dll")
    touch(d / "nvngx_dlss.dll")
    # Remix
    i, d = game("Remix")
    touch(d / ".trex/d3d9.dll")
    touch(d / "nvngx_dlss.dll")
    i, d = game("RemixBin", "bin")
    touch(i / ".trex/d3d9.dll")
    i, d = game("RemixEmpty")
    (d / ".trex").mkdir()
    # MGS V: off the standalone steer
    i, d = game("Mgsv")
    touch(d / "mgsvtpp.exe")
    i, d = game("MgsvInst", "bin")
    touch(i / "mgsgzs.exe")
    i, d = game("MgsvDir")
    (d / "mgsvmgo.exe").mkdir()
    # read-only and hidden files are still files
    i, d = game("Attrs")
    touch(d / "nvngx_dlss.dll")
    touch(d / "ffx_fsr2_api_x64.dll")
    os.chmod(d / "nvngx_dlss.dll", 0o444)
    subprocess.run(["attrib", "+h", str(d / "ffx_fsr2_api_x64.dll")], capture_output=True)
    # 6000-folder budget: the runtime is past it
    i, d = game("Huge")
    for k in range(6010):
        (d / f"d{k:05d}").mkdir()
    touch(d / "d06005" / "nvngx_dlss.dll")
    # a file where a folder should be, and a folder that is not there
    touch(base / "NotAFolder.txt", "x")
    F["NotAFolder"] = (base / "NotAFolder.txt", base / "NotAFolder.txt")
    F["Missing"] = (base / "Missing" / "bin", base / "Missing")
    F["MixedCase"] = (base / "nvbeside", base / "NVBESIDE")
    F["Trailing"] = (Path(str(base / "Unreal") + "\\"), Path(str(base / "Unreal") + "/."))
    # DLSS 5 the game ships itself (built_in_nr): Hogwarts' layout (#14),
    # the plugin beside the exe, and every way a mod's copy must not count
    sl = ("Engine", "Plugins", "Runtime", "Nvidia", "StreamlineCore", "Binaries", "ThirdParty", "Win64")
    i, d = game("NrHogwarts", "Phoenix/Binaries/Win64")
    touch(i / "HogwartsLegacy.exe")
    for n in ("sl.interposer.dll", "sl.common.dll", "nvngx_dlssnr.dll"):
        touch(d.joinpath(*sl) / n)
    touch(d / "Engine/Plugins/Runtime/Nvidia/DLSS/Binaries/ThirdParty/Win64/nvngx_dlss.dll")
    i, d = game("NrPlugin")
    touch(d / "sl.dlss_nr.dll")
    touch(d / "SL.DLSS_NR.DLL.bak")
    i, d = game("NrPluginAndRuntime", "bin/x64")
    touch(i / "sl.dlss_nr.dll")
    touch(i / "NVNGX_DLSSNR.DLL")
    i, d = game("NrModBeside", "bin/x64")
    for n in ("sl.interposer.dll", "nvngx_dlssnr.dll", "dxgi.dll", "ReShade.ini"):
        touch(i / n)
    i, d = game("NrAddonBeside")
    for n in ("sl.common.dll", "nvngx_dlssnr.dll", "Other.ADDON64"):
        touch(d / n)
    i, d = game("NrOursRecorded")
    for n in ("sl.interposer.dll", "nvngx_dlssnr.dll"):
        touch(d / n)
    touch(d / MAN, json.dumps({"files": ["nvngx_dlssnr.dll"]}))
    i, d = game("NrNotOnRecord")
    for n in ("sl.reflex.dll", "nvngx_dlssnr.dll", "dlss5-feed.addon64"):
        touch(d / n)
    touch(d / MAN, json.dumps({"files": ["dlss5-feed.addon64"]}))
    i, d = game("NrBadRecord")
    for n in ("sl.dlss.dll", "nvngx_dlssnr.dll"):
        touch(d / n)
    touch(d / MAN, "[1")
    i, d = game("NrBackup")
    for n in ("sl.dlss_g.dll", "nvngx_dlssnr.dll", "nvngx_dlssnr.dll" + BAK, "renodx-dlss5.addon64"):
        touch(d / n)
    i, d = game("NrAlone", "Binaries/Win64")
    touch(i / "nvngx_dlssnr.dll")
    touch(d / "nvngx_dlssnr.dll")
    i, d = game("NrDirNamed")
    (d / "nvngx_dlssnr.dll").mkdir()
    touch(d / "sl.interposer.dll")
    (d / "sl.dlss_nr.dll").mkdir()
    i, d = game("NrDeep", "Game/Binaries/Win64")
    touch(i / "sl.interposer.dll")
    for n in ("sl.common.dll", "sl.dlss.dll", "nvngx_dlssnr.dll"):
        touch(d / "Plugins/Streamline/bin" / n)
    return F


def _shared() -> list:
    """Compatibility lists that do and do not move the recommendation."""
    def cls(table):
        return {"by_class": table}

    def wf(w, f):
        return {"worked": w, "failed": f}

    out = [None, {}, [1, 2], "text", 0,
           cls({"DX12/none": {"feeder": wf(5, 35), "standalone": wf(35, 5), "bridge": wf(20, 5)}}),
           cls({"DX12/none": {"feeder": wf(30, 10), "standalone": wf(31, 9)}}),
           cls({"DX12/dlss": {"optiscaler": wf(2, 28), "native": wf(29, 1), "upstream": wf(30, 0)}}),
           cls({"DX12/dlss": {"native": wf(2, 28), "optiscaler": wf(29, 1)}}),
           cls({"DX12/none": {"feeder": wf(1, 40), "uplift": wf(40, 0)}}),
           cls({"DX12/none": {"feeder": {"worked": "x"}, "standalone": wf(40, 0)}}),
           cls({"DX12/none": []}), cls([1]), {"by_class": "x"},
           {"games": [1], "by_class": {"DX12/none": {"feeder": wf(1, 30), "standalone": wf(30, 0)}}},
           cls({"VULKAN/none": {"feeder": wf(5, 40), "bridge": wf(35, 5)},
                "DX11/dlss": {"bridge": wf(1, 29), "optiscaler": wf(29, 1)},
                "DX11/none": {"feeder": wf(1, 29), "renodx": wf(29, 1)},
                "DX12/fsr": {"feeder": wf(2, 28), "optiscaler": wf(30, 0)},
                "DX12/xess": {"feeder": wf(2, 28), "optiscaler": wf(30, 0)},
                "UNKNOWN/none": {"feeder": wf(2, 28), "bridge": wf(30, 0)},
                "OPENGL/none": {"feeder": wf(2, 28)},
                "DX9/none": {"renodx": wf(1, 30), "uplift": wf(30, 0)}}),
           ]
    steer = {"DX12/none": {"feeder": wf(1, 40), "standalone": wf(40, 0)},
             "DX12/dlss": {"optiscaler": wf(1, 40), "native": wf(40, 0)}}
    out.append({"by_class": steer, "games": {"game.exe": {"routes": {"feeder": wf(3, 2)}}}})
    out.append({"by_class": steer, "games": {"game.exe": {"routes": {"feeder": wf(2, 2)}}}})
    out.append({"by_class": steer, "games": {"game.exe": {"routes": {"feeder": wf("3", 2)}}}})
    out.append({"by_class": steer, "games": {"game.exe": {"routes": [1]}}})
    out.append({"by_class": steer, "games": {"game.exe": {"routes": {"feeder": [1]}}}})
    out.append({"by_class": steer, "games": {"game.exe": {"routes": {"feeder": wf(10 ** 30, 0)}}}})
    out.append({"by_class": {"DX12/none": {"feeder": wf(10 ** 400, 0), "standalone": wf(40, 0)}}})
    out.append({"by_class": {"DX12/none": {"feeder": wf(1.5, 40.9), "standalone": wf(True, 39)}}})
    return [None if x is None else json.dumps(x) for x in out]


EXES = [(None, None), ("C:/x/game.exe", "path"), ("GAME.EXE", "str"), ("", "str"), ("C:/x/other.exe", "path")]


def _detect(inst, folder, api, bits, sm, drv, shared=None, exe=(None, None)):
    return {"op": "detect", "install_dir": str(inst), "folder": str(folder), "api": api, "bitness": bits,
            "sm": sm, "driver": drv, "shared": shared, "exe": exe[0], "exe_kind": exe[1]}


AMD_PCS = [["AMD Radeon RX 9070 XT"], ["AMD Radeon RX 6800"],
           ["AMD Radeon 780M Graphics", "NVIDIA GeForce RTX 4060 Laptop GPU"],
           ["AMD Radeon(TM) Graphics"], ["Intel(R) Arc(TM) A770"], []]

CORE = ("Empty", "Unreal", "NvBeside", "NvOursMarker", "NvSwapped", "FsrBeside", "XessDeep", "Remix",
        "Mgsv", "MgsvInst", "DataStreamline", "FsrAndDlss")


def requests(base: Path, games: list[Path]):
    yield {"op": "consts"}
    F = fixtures(base)
    shared = _shared()
    for name, (inst, folder) in F.items():
        yield {"op": "detect_routes", "install_dir": str(inst), "folder": str(folder), "api": "DX12", "bitness": 64}
        for api in APIS:
            for bits in (64, 32):
                for sm in (None, 89, 120):
                    for drv in (None, "616.64"):
                        yield _detect(inst, folder, api, bits, sm, drv)
                # the same game on a Radeon PC (the amd route), on a PC with
                # a Radeon beside an RTX card, and on an old Radeon
                for ad in AMD_PCS:
                    yield {**_detect(inst, folder, api, bits, None, None), "adapters": ad}
        for n in ("nvngx_dlss.dll", "NVNGX_DLSS.DLL", "nvngx_dlssd.dll", "nvngx_dlssg.dll", "ffx_fsr3_x64.dll",
                  "libxess_fg.dll", "dxgi.dll", "nvngx_", ""):
            for d in {inst, folder}:
                yield {"op": "ours", "folder": str(d), "name": n}
                yield {"op": "theirs", "folder": str(d), "name": n}
        yield {"op": "built_in_nr", "install_dir": str(inst), "folder": str(folder)}
        yield {"op": "built_in_nr", "install_dir": str(inst), "folder": str(folder), "evidence": []}
        yield {"op": "built_in_nr", "install_dir": str(inst), "folder": str(folder),
               "evidence": ["sl.interposer.dll", "Engine/x/nvngx_dlss.dll", str(base / "Elsewhere" / "a.dll"),
                            "..\\up\\b.dll", "", "Plugins/Streamline/bin/sl.dlss.dll"]}
        for d in {inst, folder}:
            yield {"op": "install_here", "folder": str(d)}
            yield {"op": "find", "folder": str(d)}
            yield {"op": "find", "folder": str(d), "skip": str(inst)}
            yield {"op": "find", "folder": str(d), "names": ["nvngx_dlssd.dll"]}
            yield {"op": "find", "folder": str(d), "names": list(dlss.UPSCALER_FILES), "extra_skip": ["optiscaler"]}
            yield {"op": "find_upscaler", "folder": str(d), "skip": str(inst)}
            yield {"op": "find_upscaler", "folder": str(d)}
            yield {"op": "walk_key", "path": str(d)}
            for sub in ("data", "Content", "Saved", "x"):
                yield {"op": "holds_runtime", "path": str(d / sub)}
    for name in CORE:
        inst, folder = F[name]
        for api in APIS:
            for bits in BITS:
                for sm in SMS:
                    for drv in DRIVERS:
                        yield _detect(inst, folder, api, bits, sm, drv)
        for k, sh in enumerate(shared):
            for exe in (EXES if k in (0, 5, 16, 17, 18) else EXES[1:3]):
                for api in ("DX9", "DX11", "DX12", "Vulkan", "UNKNOWN", None):
                    for sm in (None, 61, 120):
                        for drv in (None, "616.64"):
                            yield _detect(inst, folder, api, 64, sm, drv, sh, exe)
            yield _detect(inst, folder, "DX12", 32, 89, None, sh, EXES[1])
    # the walk cache: a second ask is the first answer, forget clears it,
    # another spelling of the folder is the same key, names are part of it
    d = F["NvBeside"][1]
    new = d / "late" / "nvngx_dlssg.dll"
    for steps in (
            [{"do": "walked", "folder": str(d)}, {"do": "touch", "path": str(new)},
             {"do": "walked", "folder": str(d)}, {"do": "walked", "folder": str(d) + "\\"},
             {"do": "walked", "folder": str(d).upper()}, {"do": "keys"},
             {"do": "forget", "folder": str(d) + "/."}, {"do": "keys"}, {"do": "walked", "folder": str(d)},
             {"do": "walked", "folder": str(d), "names": ["nvngx_dlssg.dll"]},
             {"do": "walked", "folder": str(d), "skip": str(d / "bin")}, {"do": "keys"},
             {"do": "rm", "path": str(new)}, {"do": "forget", "folder": None}, {"do": "keys"},
             {"do": "walked", "folder": str(d)}],
            [{"do": "walked", "folder": str(base / "Missing")}, {"do": "keys"},
             {"do": "walked", "folder": str(base / "NotAFolder.txt")}, {"do": "keys"},
             {"do": "forget", "folder": str(base / "Nothing")}, {"do": "keys"}],
    ):
        yield {"op": "script", "steps": steps}
    # pure rules
    for route in list(dlss.ALL_ROUTES) + ["", "nope"]:
        for api in APIS:
            for native in (True, False):
                for sm in (None, 75, 119, 120):
                    for up in ("", "fsr", "xess", "x"):
                        yield {"op": "fit", "route": route, "api": api, "native": native, "sm": sm, "upscaler": up}
        for drv in DRIVERS + ["616.55", "616.56.0", "999", "616.64x"]:
            for off in (None, [], ["standalone"], ["feeder", "bridge"]):
                yield {"op": "driver_warning", "route": route, "driver": drv, "offered": off}
    for api in APIS + ["vulkan", "opengl", "Dx9"]:
        for bits in BITS + [16]:
            yield {"op": "uplift_fits", "api": api, "bitness": bits}
            yield {"op": "standalone_fits", "api": api, "bitness": bits}
    for exe in ["quake3.exe", "C:/q/Quake3.EXE", "OpenMW.exe", "Mafia II Definitive Edition.exe",
                "forspoken.exe", "x.exe", "", None, "C:/a/"]:
        for kind in ("path", "str"):
            for api in ("OpenGL", "DX11", "", None, "opengl"):
                yield {"op": "quirks", "exe": exe, "exe_kind": kind, "api": api}
    for ev in ([], ["a/ffx_fsr2_api_x64.dll"], ["LIBXESS.DLL"], ["x\\libxess.dll", "ffx_fsr3_x64.dll"],
               ["nvngx_dlss.dll"], [""], ["a/b/"]):
        yield {"op": "upscaler_kind", "evidence": ev}
    for sm in (None, 0, 75, 89, 119, 120, 121):
        yield {"op": "built_in_nr_note", "sm": sm}
    # this machine's games
    if games:
        from core import games as gm
        for g in gm.scan_all():
            try:
                inst, folder = Path(g.install_dir), Path(g.folder)
            except Exception:
                continue
            exe = (str(g.exe), "path") if getattr(g, "exe", None) else (None, None)
            for sm in (None, 89, 120):
                for drv in (None, "616.64"):
                    yield _detect(inst, folder, g.api, g.bitness or 0, sm, drv, None, exe)
            for api in ("DX11", "DX12", "Vulkan"):
                yield _detect(inst, folder, api, 64, 89, "617.14", shared[5], exe)
            yield {"op": "find", "folder": str(folder), "skip": str(inst)}
            yield {"op": "find_upscaler", "folder": str(folder), "skip": str(inst)}
            yield {"op": "built_in_nr", "install_dir": str(inst), "folder": str(folder)}
            yield {"op": "quirks", "exe": exe[0], "exe_kind": "path", "api": g.api}
            for n in ("nvngx_dlss.dll", "nvngx_dlssd.dll", "nvngx_dlssg.dll"):
                yield {"op": "ours", "folder": str(inst), "name": n}
