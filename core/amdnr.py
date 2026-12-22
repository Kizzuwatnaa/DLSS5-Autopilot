r"""The amd route: TheAutomatic's DLSSNR-AMD on a Radeon card.

DLSSNR-AMD re-implements DLSS 5's neural-rendering network as Vulkan compute
shaders, so a Radeon runs it with no NVIDIA runtime at all (vetted CLEAN
2026-12-12, _tools/upstream_watch.py WATCHED). RDNA4 is its main target;
RDNA3 and RDNA3.5 run it on Windows as experimental (gpu.amd_arch).

Its Windows package is one zip per bitness with an install.ps1 of its own.
That script is read, never run: this module copies the package's files the
way the script places them, and the installer records every one of them, so
'uninstall' and a failed install's roll-back work as on every other route.

The model is not in the package. It is read out of NVIDIA's
nvngx_dlssnr.dll (310.9.16 holds both networks, 310.8.0 only
CC_SILVER_AARDWOLD) by the package's own model-tools\dlssnr_extract_model.exe,
and every model file is checked against the SHA-256 the package's script
pins before a byte of it reaches a game. The DLL comes from the same build
list the NVIDIA routes take it from; it is never loaded or run. The two
_OPTIMIZED networks are made from the models and the package's .delta files
(XOR, the script's New-DeltaWeights), their int4 layers by the package's
dlssnr-int4-weights.exe, each checked against the package's .sha256; one
that fails is left out and greyed out in game, as the package's own
installer does.

Every step that can refuse runs in prepare(), before the installer writes
anything into the game folder (dlss5-refuse-before-the-first-write).

PolyForm Noncommercial: fetched from the project's own release page, never
mirrored.

Sub-routes, as the package names them: "optiscaler" for a 64-bit DirectX
11/12 or Vulkan game with a DLSS, FSR or XeSS option, "reshade-feeder" for
other DirectX 10/11/12 games. Its DirectX 9 and Vulkan ReShade routes (DXVK
and a Vulkan layer of its own in the game folder) and its standalone route
are not offered here.
"""
from __future__ import annotations

import hashlib
import re
import shutil
import subprocess
import zipfile
from pathlib import Path

from . import child, net, sources

ROUTE = "amd"
REPO = "TheAutomatic/DLSSNR-AMD"
# Prereleases only, and /releases/latest names an older release than the
# list: the list is the source.
LIST_API = f"https://api.github.com/repos/{REPO}/releases?per_page=20"
ZIP_RE = re.compile(r"^DLSSNR-AMD-Vulkan-Windows-([\w.\-]+?)-preview-(x86_64|i686)\.zip$", re.I)
# Same release, not the route: the launcher-only package, the RedOtter
# update archive (no OptiScaler runtime in it) and the language pack.
SKIP = ("-launcher-", "redotter", "lang-cjk")

DIR = "dlssnr-amd"                      # the runtime's folder in the game
INI = "dlssnr-amd.ini"
LOG = "dlssnr-amd.log"
CRASH = "dlssnr-amd-crash.dmp"
ADDON64, ADDON32 = "dlssnr_amd.addon64", "dlssnr_amd.addon32"
ASI = "dlssnr-amd.asi"
PROBE = "nr_present_probe.exe"
# The package's own installer leaves this record; an install made by it is
# not ours to write over.
HAND_RECORD = "dlssnr-amd-install.txt"
HAND_BACKUP = "dlssnr-amd-backup"

SUB_OPTI, SUB_RESHADE = "optiscaler", "reshade-feeder"
OPTI_PLUGIN = "OptiScaler/plugins/" + ASI
# OptiScaler.ini keys the package's script rewrites in place: plugins load,
# OptiScaler logs, and no frame-generation key (End is NR Control's).
OPTI_KEYS = (("Plugins", "LoadAsiPlugins", "true"), ("Log", "LogToFile", "true"),
             ("Log", "LogLevel", "1"), ("Menu", "FGShortcutKey", "-1"))

# The networks; which one a game starts with is [Network] Model.
SMALL, SILVER = "CC_SMALL_FP8", "CC_SILVER_AARDWOLD"
SMALL_OPT, SILVER_OPT = "CC_SMALL_FP8_OPTIMIZED", "CC_SILVER_AARDWOLD_OPTIMIZED"
# install.ps1's $SmallFp8Sha / $ModelSha (0.1.1m1).
MODEL_SHA = {SMALL + ".bin": "7e966e2639dbec6596aa0bac3b8761137d2c40ca8cb4aca30df7ca10043c6e33",
             SILVER + ".bin": "2b41c888cf4155b8958c665ba64018ab0bd25c85fc71a2b6db86d0d04d1f7fbd"}
# NVIDIA's 310.9.16 holds both models; 310.8.0 CC_SILVER_AARDWOLD only
# (which build-list entries those are: DLSSNR_PICKS, below).
EXTRACTOR = "model-tools/dlssnr_extract_model.exe"
INT4_TOOL = "model-tools/dlssnr-int4-weights.exe"
TOOL_SECONDS = 600
# Only these parts of the zip are used; DXVK, the standalone proxy, the
# Vulkan loader and the package's scripts are never unpacked.
UNPACK = ("reshade/", "optiscaler/", "dlssnr-amd/", "ini/", "model-tools/",
          SMALL_OPT + "/", SILVER_OPT + "/", "LICENSE", "NOTICE", "README.txt")


def asset_bits(name: str) -> int | None:
    m = ZIP_RE.match(name or "")
    if not m or any(s in name.lower() for s in SKIP):
        return None
    return 64 if m.group(2).lower() == "x86_64" else 32


def pick_asset(rels, bits: int) -> tuple[str, str, str, str] | None:
    """(tag, asset name, url, sha256 or "") of the newest release carrying
    the package for `bits`, from the API's release list."""
    rows = [r for r in (rels if isinstance(rels, list) else [])
            if isinstance(r, dict) and not r.get("draft")]
    rows.sort(key=lambda r: str(r.get("published_at") or ""), reverse=True)
    for r in rows:
        for a in r.get("assets") or []:
            if not isinstance(a, dict):
                continue
            name = str(a.get("name") or "")
            url = str(a.get("browser_download_url") or "")
            if url and asset_bits(name) == bits:
                dig = str(a.get("digest") or "")
                sha = dig[7:].lower() if dig.lower().startswith("sha256:") else ""
                return str(r.get("tag_name") or "?"), name, url, sha
    return None


def resolve(bits: int) -> tuple[str, str, str, str]:
    """(tag, asset name, url, sha256 or "") of the package for this bitness.

    The API's list, then github.com's pages, then the newest copy in the
    cache (dlss5-download-shapes-rot)."""
    errors: list[str] = []
    try:
        hit = pick_asset(sources._json(LIST_API), bits)
        if hit:
            return hit
        errors.append(f"no release carries a {bits}-bit DLSSNR-AMD-Vulkan-Windows package")
    except Exception as e:
        errors.append(f"GitHub: {e}")
    try:
        for tag, _pre in sources.release_tags_html(REPO)[:4]:
            for name, url in sources.release_assets_html(REPO, tag).items():
                if asset_bits(name) == bits and url:
                    return tag, name, url, ""
    except Exception as e:
        errors.append(f"github.com: {e}")
    try:
        cached = sorted((p for p in net.cache_dir().glob("DLSSNR-AMD-Vulkan-Windows-*.zip")
                         if asset_bits(p.name) == bits),
                        key=lambda p: p.stat().st_mtime)
        if cached:
            m = ZIP_RE.match(cached[-1].name)
            return "v" + m.group(1), cached[-1].name, cached[-1].as_uri(), ""
    except Exception as e:
        errors.append(f"cache: {e}")
    raise RuntimeError("Could not find a DLSSNR-AMD release: " + "; ".join(errors))


def sub_route(api: str, bits: int | None, native_dlss: bool = False,
              upscaler: str = "") -> str | None:
    """The package's route for this game, or None when none is offered."""
    a = str(api or "").upper()
    if bits == 64 and a in ("DX11", "DX12", "VULKAN") and (native_dlss or upscaler):
        return SUB_OPTI
    if a in ("DX10", "DX11") and bits in (32, 64):
        return SUB_RESHADE
    if a == "DX12" and bits == 64:
        return SUB_RESHADE
    return None


def why_not(api: str, bits: int | None) -> str:
    """The sentence for a game sub_route() offers nothing for."""
    a = str(api or "").upper()
    if a == "DX12" and bits == 32:
        return ("DLSSNR-AMD does not run on 32-bit DirectX 12 games.")
    if a == "VULKAN":
        return ("DLSSNR-AMD reaches a Vulkan game without a DLSS, FSR or XeSS "
                "option only through a Vulkan loader and layer of its own in "
                "the game folder; this tool does not install that part.")
    if a == "DX9":
        return ("DLSSNR-AMD reaches DirectX 9 games only through DXVK and a "
                "Vulkan layer of its own in the game folder; this tool does "
                "not install that part.")
    return (f"DLSSNR-AMD runs on DirectX 10/11/12 games, and on 64-bit Vulkan "
            f"games with a DLSS, FSR or XeSS option; this game reads as "
            f"{api or 'an unknown API'}.")


# ------------------------------------------------------------- the package

def package_dir(zip_name: str) -> Path:
    return net.cache_dir() / "dlssnr-amd" / Path(zip_name).stem


def unpack(zpath: Path, dest: Path, sha: str = "") -> Path:
    """The package's used parts unpacked into `dest`, once per zip.

    The zip is checked against the digest GitHub lists for it first; a zip
    that does not match is deleted, or every retry reads the same one."""
    done = dest / ".complete"
    if done.is_file():
        return dest
    if sha and net.sha256(zpath).lower() != sha.lower():
        try:
            zpath.unlink()
        except OSError:
            pass
        raise RuntimeError(f"{zpath.name} does not match the SHA-256 its release "
                           f"lists - the download is damaged. Install again.")
    if dest.exists():
        shutil.rmtree(dest, ignore_errors=True)
    dest.mkdir(parents=True, exist_ok=True)
    base = dest.resolve()
    with zipfile.ZipFile(zpath) as zf:
        for info in zf.infolist():
            name = info.filename.replace("\\", "/")
            if info.is_dir() or not name.startswith(UNPACK):
                continue
            out = (dest / name).resolve()
            if base not in out.parents:
                continue                # "../" or a drive in a member name
            out.parent.mkdir(parents=True, exist_ok=True)
            with zf.open(info) as src, open(out, "wb") as dst:
                shutil.copyfileobj(src, dst, 1 << 20)
    done.write_text(sha or "unchecked", encoding="utf8")
    return dest


# ------------------------------------------------------------- the models

def _sha(path: Path) -> str:
    return net.sha256(path).lower() if path.is_file() else ""


def _pinned(path: Path) -> str:
    """The hash a package .sha256 file names (its first word), or ""."""
    try:
        word = path.read_text(encoding="utf-8-sig").split()[0].lower()
    except (OSError, IndexError):
        return ""
    return word if re.fullmatch(r"[0-9a-f]{64}", word) else ""


def models_dir() -> Path:
    return net.cache_dir() / "dlssnr-amd" / "models"


def cached_models() -> dict[str, Path]:
    """The extracted models kept from an earlier install, checked."""
    out = {}
    for name, sha in MODEL_SHA.items():
        p = models_dir() / name
        if _sha(p) == sha:
            out[name] = p
    return out


def _run(args: list[str], log) -> int:
    """One of the package's tools, with a time limit; its output to the log."""
    try:
        r = child.run(args, capture_output=True, timeout=TOOL_SECONDS,
                      creationflags=0x08000000)
    except subprocess.TimeoutExpired:
        log(f"      {Path(args[0]).name} did not finish in {TOOL_SECONDS} s")
        return -1
    except OSError as e:
        log(f"      {Path(args[0]).name} could not start ({e})")
        return -1
    for raw in ((r.stdout or b"") + b"\n" + (r.stderr or b"")).splitlines()[-6:]:
        line = raw.decode("utf8", "replace").strip()
        if line:
            log(f"      {line}")
    return r.returncode


def extract_models(pkg: Path, dll: Path, log) -> dict[str, Path]:
    """CC_SILVER_AARDWOLD.bin (and from 310.9.16 CC_SMALL_FP8.bin) read out
    of `dll` by the package's extractor, checked, kept in the cache."""
    have = cached_models()
    if SMALL + ".bin" in have and SILVER + ".bin" in have:
        log("      the models extracted earlier are used (SHA-256 checked)")
        return have
    out = models_dir() / "new"
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir(parents=True, exist_ok=True)
    rc = _run([str(pkg / EXTRACTOR), str(dll), str(out)], log)
    got: dict[str, Path] = {}
    for name, sha in MODEL_SHA.items():
        p = out / name
        if not p.is_file():
            continue
        if _sha(p) != sha:
            shutil.rmtree(out, ignore_errors=True)
            raise RuntimeError(f"The model DLSSNR-AMD read out of nvngx_dlssnr.dll "
                               f"({name}) has the wrong SHA-256 - that DLL is not "
                               f"310.9.16-nvidia or 310.8.0. Nothing was installed.")
        keep = models_dir() / name
        shutil.move(str(p), str(keep))
        got[name] = keep
    shutil.rmtree(out, ignore_errors=True)
    if SILVER + ".bin" not in got:
        raise RuntimeError(f"DLSSNR-AMD could not read the model out of "
                           f"nvngx_dlssnr.dll (exit code {rc}): it takes "
                           f"310.9.16-nvidia or 310.8.0 only. Nothing was installed.")
    return {**have, **got}


def delta(base: bytes, diff: bytes) -> bytes:
    """A model pack with the package's difference file applied: each entry
    XOR the base pack's, entries the base lacks added after its own
    (install.ps1's New-DeltaWeights, byte for byte). Raises ValueError."""
    u32 = lambda b, at: int.from_bytes(b[at:at + 4], "little")
    u64 = lambda b, at: int.from_bytes(b[at:at + 8], "little")
    if base[:8] != b"NRMODEL1":
        raise ValueError("not a model pack")
    count_pack = u32(base, 8)
    index: dict[str, tuple[int, int]] = {}
    at = 16
    for _ in range(count_pack):
        n = u32(base, at)
        name = base[at + 4:at + 4 + n].decode("utf8")
        index[name] = (u64(base, at + 4 + n), u64(base, at + 12 + n))
        at += 4 + n + 16
    index_end = at
    if diff[:8] != b"NRXDIFF1":
        raise ValueError("not a weights difference")
    count = u32(diff, 8)
    pack = bytearray(base)
    added: list[tuple[str, bytes]] = []
    at = 12
    for _ in range(count):
        n = u32(diff, at)
        name = diff[at + 4:at + 4 + n].decode("utf8")
        size = u64(diff, at + 4 + n)
        at += 4 + n + 8
        chunk = diff[at:at + size]
        if len(chunk) != size:
            raise ValueError(f"{name}: the difference is cut short")
        if name not in index:
            slash = name.find("/")
            src = name[slash + 1:] if slash >= 0 else ""
            if src not in index or index[src][1] != size:
                raise ValueError(f"{name}: an added entry without {src} of {size} bytes")
            off = index[src][0]
            orig = base[off:off + size]
            added.append((name, (int.from_bytes(orig, "little")
                                 ^ int.from_bytes(chunk, "little")).to_bytes(size, "little")))
        else:
            off, have = index[name]
            if have != size:
                raise ValueError(f"{name}: not in the pack with {size} bytes")
            mine = bytes(pack[off:off + size])
            pack[off:off + size] = (int.from_bytes(mine, "little")
                                    ^ int.from_bytes(chunk, "little")).to_bytes(size, "little")
        at += size
    if at != len(diff):
        raise ValueError(f"{len(diff) - at} bytes left over")
    if not added:
        return bytes(pack)
    grow = sum(4 + len(nm.encode("utf8")) + 16 for nm, _ in added)
    out = bytearray(pack[:8])
    out += (count_pack + len(added)).to_bytes(4, "little") + bytes(pack[12:16])
    at = 16
    for _ in range(count_pack):
        n = u32(pack, at)
        out += pack[at:at + 4 + n]
        out += (u64(pack, at + 4 + n) + grow).to_bytes(8, "little")
        out += pack[at + 12 + n:at + 20 + n]
        at += 4 + n + 16
    end = len(pack) + grow
    for nm, data in added:
        nb = nm.encode("utf8")
        out += len(nb).to_bytes(4, "little") + nb + end.to_bytes(8, "little") \
            + len(data).to_bytes(8, "little")
        end += len(data)
    out += pack[index_end:]
    for _nm, data in added:
        out += data
    return bytes(out)


def made_models(pkg: Path, models: dict[str, Path], log) -> tuple[dict[str, Path], list[str]]:
    """The _OPTIMIZED networks and their int4 layers, made once per package
    from the extracted models; (files by name, notes on what was left out)."""
    work = pkg / "_made"
    work.mkdir(exist_ok=True)
    made: dict[str, Path] = {}
    notes: list[str] = []
    for net_name, base_name in ((SMALL_OPT, SMALL), (SILVER_OPT, SILVER)):
        dfile = pkg / net_name / (net_name + ".delta")
        want = _pinned(pkg / net_name / (net_name + ".bin.sha256"))
        out = work / (net_name + ".bin")
        if not dfile.is_file() or not want or base_name + ".bin" not in models:
            continue
        if _sha(out) != want:
            try:
                out.write_bytes(delta(models[base_name + ".bin"].read_bytes(), dfile.read_bytes()))
            except (OSError, ValueError) as e:
                log(f"      {net_name}: {e}")
            if _sha(out) != want:
                out.unlink(missing_ok=True)
                notes.append(f"{net_name} could not be made from this package; it is "
                             f"greyed out in game, the other networks run.")
                continue
        made[net_name + ".bin"] = out
    tool = pkg / INT4_TOOL
    for net_name, tables, outs in (
            (SILVER_OPT, SILVER_OPT + "-ultra", ((SILVER_OPT + "_INT4.bin", False),)),
            (SMALL_OPT, SMALL_OPT + "-ultra", ((SMALL_OPT + "_INT4.bin", False),
                                               (SMALL_OPT + "_INT4_SINK.bin", True)))):
        src = made.get(net_name + ".bin")
        data = pkg / DIR / tables
        if src is None or not data.is_dir() or not tool.is_file():
            continue
        for fname, sink in outs:
            want = _pinned(pkg / "model-tools" / (fname + ".sha256"))
            out = work / fname
            if not want:
                continue
            if _sha(out) != want:
                args = [str(tool), "--network", net_name] + (["--sink"] if sink else []) \
                    + [str(src), str(data), str(out)]
                _run(args, log)
                if _sha(out) != want:
                    out.unlink(missing_ok=True)
                    notes.append(f"{net_name}'s int4 layers ({fname}) could not be "
                                 f"made; its fastest levels are greyed out in game.")
                    break
            made[fname] = out
    return made, notes


# ------------------------------------------------------------- placement

def _tree(src: Path, rel: str) -> list[tuple[Path, str]]:
    out = []
    for p in sorted(src.rglob("*")):
        if p.is_file():
            out.append((p, rel + "/" + p.relative_to(src).as_posix()))
    return out


def files(pkg: Path, sub: str, bits: int, models: dict[str, Path]) -> list[tuple[Path, str]]:
    """(source, game-relative path) of every file the route copies, in the
    order install.ps1 places them. The two ini files are written apart."""
    out: list[tuple[Path, str]] = []
    out += [(p, r) for p, r in _tree(pkg / DIR, DIR) if r.lower() != (DIR + "/" + INI).lower()]
    for name, p in sorted(models.items()):
        out.append((p, f"{DIR}/{name}"))
    if sub == SUB_OPTI:
        rel = pkg / "optiscaler" / "release"
        out.append((rel / "OptiScaler.dll", "dxgi.dll"))
        out += _tree(rel / "OptiScaler", "OptiScaler")
        out += _tree(rel / "Licenses", "OptiScaler/Licenses")
        for n in ("OptiScaler_LICENSE.txt", "OptiScaler_SOURCE.txt"):
            out.append((pkg / "optiscaler" / n, "OptiScaler/Licenses/" + n))
        out.append((pkg / "optiscaler" / "asi" / ASI, OPTI_PLUGIN))
        out.append((pkg / "optiscaler" / "asi" / PROBE, f"{DIR}/{PROBE}"))
        return out
    addon = ADDON64 if bits == 64 else ADDON32
    rs = pkg / "reshade"
    for p in sorted(rs.iterdir()) if rs.is_dir() else []:
        n = p.name
        if n in ("ReShadePreset-d3d9.ini", "vk-override", "ReShade32.dll", "ReShade64.dll"):
            continue
        if n.lower().endswith((".addon32", ".addon64")) and n != addon:
            continue
        out += _tree(p, n) if p.is_dir() else [(p, n)]
    out.append((rs / f"ReShade{bits}.dll", "dxgi.dll"))
    return out


def missing(pkg: Path, sub: str, bits: int) -> list[str]:
    """Package parts this route needs that the unpacked package lacks."""
    need = [f"ini/{_ini_source(sub)}", EXTRACTOR, DIR]
    if sub == SUB_OPTI:
        need += ["optiscaler/release/OptiScaler.dll", "optiscaler/release/OptiScaler.ini",
                 "optiscaler/release/OptiScaler", f"optiscaler/asi/{ASI}", f"optiscaler/asi/{PROBE}"]
    else:
        need += [f"reshade/ReShade{bits}.dll",
                 f"reshade/{ADDON64 if bits == 64 else ADDON32}", "reshade/reshade-shaders"]
    return [n for n in need if not (pkg / n).exists()]


def _ini_source(sub: str) -> str:
    # The RenoDX style is the package's default; the OptiScaler route has a
    # file of its own for it, the ReShade routes switch [RenoDX] Enabled on.
    return ("dlssnr-amd-optiscaler-renodx.ini" if sub == SUB_OPTI
            else "dlssnr-amd-addon.ini")


def start_model(models: dict[str, Path]) -> str:
    return SMALL if SMALL + ".bin" in models else SILVER


def ini_text(pkg: Path, sub: str, model: str) -> str:
    """dlssnr-amd.ini for this route: the package's file with the network a
    game starts with and, on the ReShade route, the RenoDX style switched
    on. Raises RuntimeError when the file is not as the script expects."""
    return ini_edit((pkg / "ini" / _ini_source(sub)).read_text(encoding="utf-8-sig"),
                    sub, model)


def ini_edit(raw: str, sub: str, model: str) -> str:
    """ini_text's edit of the package's file, given as text."""
    lines = raw.splitlines()
    section, did_model, did_renodx = "", False, sub == SUB_OPTI
    for i, line in enumerate(lines):
        m = re.match(r"^\[([^\]]+)\]", line)
        if m:
            section = m.group(1)
            continue
        if section == "RenoDX" and sub != SUB_OPTI and line == "Enabled = 0":
            lines[i] = "Enabled = 1"
            did_renodx = True
        elif section == "Network" and line.startswith("Model = "):
            lines[i] = f"Model = {model}"
            did_model = True
    if not did_model or not did_renodx:
        raise RuntimeError("The DLSSNR-AMD package's dlssnr-amd.ini is not as "
                           "expected ([Network] Model or [RenoDX] Enabled is "
                           "missing) - its layout changed. Nothing was installed.")
    return "\r\n".join(lines) + "\r\n"


def opti_ini(raw: str) -> str:
    """OptiScaler.ini with OPTI_KEYS set where the release has them, first
    occurrence per section. Raises RuntimeError naming a key it lacks."""
    nl = "\r\n" if "\r\n" in raw else "\n"
    lines = raw.split(nl)
    want = {f"{s}|{k}": v for s, k, v in OPTI_KEYS}
    seen: set[str] = set()
    section = None
    for i, line in enumerate(lines):
        m = re.match(r"^\s*\[([^\]]+)\]", line)
        if m:
            section = m.group(1)
            continue
        m = re.match(r"^\s*([A-Za-z0-9_]+)\s*=", line)
        if section and m:
            key = f"{section}|{m.group(1)}"
            if key in want and key not in seen:
                lines[i] = f"{m.group(1)}={want[key]}"
                seen.add(key)
    for s, k, _v in OPTI_KEYS:
        if f"{s}|{k}" not in seen:
            raise RuntimeError(f"OptiScaler.ini in the DLSSNR-AMD package has no "
                               f"[{s}] {k} - not the OptiScaler it was made with. "
                               f"Nothing was installed.")
    return nl.join(lines)


# ------------------------------------------------------------- the log

# The log lines that count NR frames; group 1..4 holds the count. ASCII
# digits only: the Rust twin's [0-9] (Python's \d also takes Unicode digits).
RAN_RE = (r"\[nr\] (?:last [0-9]+ s|session): ([0-9]+) evaluations ran NR"
          r"|\[d3d12\] last [0-9]+ s: ([0-9]+) frames ran NR"
          r"|\[nr\] frames: ([0-9]+) enhanced"
          r"|: NR on ([0-9]+), rebuilt [0-9]+")
# the words of the lines read_log uses, for the report's excerpt
LOG_KEEP = ("[nr] ", "[d3d12] ", "Cannot run: ", "Not running: ", "cannot run here: ",
            "ACO Mode: off", "ACO's machine code only", "no dlssnr-amd folder",
            "OptiScaler plugin", "dlssnr-amd.asi")

def read_log(text: str) -> dict:
    """What dlssnr-amd.log says about the last run: the add-on/plugin loaded,
    NR frames, and the add-on's own reason when NR could not run.

    The words are the 0.1.1m1 add-on's and plugin's own log format strings
    (read from the binaries 2026-12-13): "[nr] last %.0f s: %llu evaluations
    ran NR, ...", "[nr] session: ...", the D3D12 passthrough's "[d3d12] last
    ...: %llu frames ran NR", "[nr] frames: %u enhanced" and frame reuse's
    "NR on %llu, rebuilt". "NR on WxH, network ..." and "Frames: N with NR"
    are overlay text and never reach the log. A count proves NR ran when it
    has a non-zero digit (no int(): a 30-digit count must not overflow one
    twin). A reason counts only after the last line that proved NR ran: the
    summary line itself quotes "Cannot run: ..." for the frames it passed."""
    loaded = bool(re.search(r"\[nr\] (?:ReShade add-on loaded from|vulkan-1\.dll is loaded)"
                            r"|OptiScaler plugin|dlssnr-amd\.asi", text))
    ran_end = -1
    for m in re.finditer(RAN_RE, text):
        if re.search(r"[1-9]", next(g for g in m.groups() if g is not None)):
            nl = text.find("\n", m.end())
            ran_end = len(text) if nl < 0 else nl
    ran = ran_end >= 0
    why = ""
    for pat in (r"no dlssnr-amd folder in[^\n]*",
                r"ACO Mode: off in this run[^\n]*",
                r"this GPU \(RDNA3\) runs NR as ACO's machine code only[^\n]*",
                r"Not running: [^\n]*",
                r"Cannot run: [^\n]*",
                r"[^\n]*cannot run here: [^\n]*"):
        m = [x.group() for x in re.finditer(pat, text) if x.start() >= ran_end]
        if m:
            why = m[-1].strip()
            break
    return {"loaded": loaded, "ran": ran, "why": why}


# ------------------------------------------------------------- the install

# Build-list labels whose nvngx_dlssnr.dll the extractor takes, best first.
# It checks the DLL's own SHA-256: rhi-repo's plain "310.9.16" is a patched
# build and is refused; "310.9.16-nvidia" is NVIDIA's file (2026-12-13).
DLSSNR_PICKS = ("310.9.16-nvidia", "310.8.0")


def dlssnr_entry(entries: list, want: str = "") -> dict | None:
    """The build-list entry to read the model from: the person's pick when
    they made one, else the first of DLSSNR_PICKS the list has."""
    rows = [e for e in entries or [] if isinstance(e, dict)]
    if want:
        return next((e for e in rows if want in (e.get("label"), e.get("tag"))), None)
    for label in DLSSNR_PICKS:
        hit = next((e for e in rows if e.get("label") == label), None)
        if hit:
            return hit
    return None


def refusal(api: str, bits: int | None, native_dlss: bool, upscaler: str,
            root: Path, card: str | None, arch: str | None,
            ignore_card: bool = False) -> str:
    """Why this install cannot start, or "": decided on the options, the card
    and the folder alone, so install() asks it before the first write."""
    if not ignore_card:
        if not card:
            return ("DLSSNR-AMD runs on a Radeon card, and this PC has none "
                    "the tool can see (or it also has an NVIDIA card, which "
                    "takes the other routes).")
        from . import gpu
        why = gpu.amd_refusal(card, arch)
        if why:
            return why
    if sub_route(api, bits, native_dlss, upscaler) is None:
        return why_not(api, bits)
    if (root / HAND_RECORD).is_file():
        return (f"DLSSNR-AMD was installed into this folder by its own "
                f"installer ({HAND_RECORD} is here). Remove that install with "
                f"its install.bat (Uninstall) first, then install again.")
    return ""


def prepare(api: str, bits: int, native_dlss: bool, upscaler: str,
            want_dlssnr: str, dl, log) -> dict:
    """Everything the install needs, fetched, made and checked before the
    first byte goes into the game folder. Raises RuntimeError with a
    sentence for the person."""
    sub = sub_route(api, bits, native_dlss, upscaler)
    if sub is None:
        raise RuntimeError(why_not(api, bits))
    tag, name, url, sha = resolve(bits)
    log(f"      DLSSNR-AMD {tag} ({name})")
    z = Path(dl(url, name))
    pkg = unpack(z, package_dir(name), sha)
    lack = missing(pkg, sub, bits)
    if lack:
        raise RuntimeError(f"The DLSSNR-AMD {tag} package has no "
                           f"{', '.join(lack)} - its layout changed. Nothing "
                           f"was installed.")
    models = cached_models()
    # The models are the same bytes whichever DLL they came from (pinned by
    # SHA-256), so once both are kept no DLL is fetched again.
    if SMALL + ".bin" not in models:
        e = dlssnr_entry(sources.rhi_catalog().get("dlssnr", []), want_dlssnr)
        if e is None:
            if SILVER + ".bin" not in models:
                raise RuntimeError(
                    f"The build list has no nvngx_dlssnr.dll "
                    f"{want_dlssnr or ' / '.join(DLSSNR_PICKS)} to read "
                    f"DLSSNR-AMD's model from. Nothing was installed.")
        else:
            f = dl(e["url"], f"dlssnr-{e['label']}.zip")
            dll = models_dir() / "dll" / "nvngx_dlssnr.dll"
            dll.parent.mkdir(parents=True, exist_ok=True)
            with zipfile.ZipFile(f) as zf:
                inner = [n for n in zf.namelist()
                         if n.replace("\\", "/").rsplit("/", 1)[-1].lower() == "nvngx_dlssnr.dll"]
                if len(inner) != 1:
                    raise RuntimeError(f"The {e['label']} download holds "
                                       f"{len(inner)} nvngx_dlssnr.dll files, "
                                       f"not one. Nothing was installed.")
                dll.write_bytes(zf.read(inner[0]))
            log(f"      reading the model out of nvngx_dlssnr.dll {e['label']}")
            try:
                models = extract_models(pkg, dll, log)
            finally:
                dll.unlink(missing_ok=True)
    made, notes = made_models(pkg, models, log)
    model = start_model(models)
    ini = ini_text(pkg, sub, model)
    opti = ""
    if sub == SUB_OPTI:
        opti = opti_ini((pkg / "optiscaler" / "release" / "OptiScaler.ini")
                        .read_text(encoding="utf-8-sig"))
    nets = [n for n in (SMALL, SMALL_OPT, SILVER, SILVER_OPT)
            if n + ".bin" in models or n + ".bin" in made]
    return {"tag": tag, "sub": sub, "pkg": pkg, "ini": ini, "opti_ini": opti,
            "model": model, "networks": nets, "notes": notes,
            "files": files(pkg, sub, bits, {**models, **made})}
