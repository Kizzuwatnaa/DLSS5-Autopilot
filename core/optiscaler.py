r"""The OptiScaler route: DLSS 5 neural rendering without ReShade at all.

Dagherbou's OptiScaler fork runs the neural-rendering model as an extra pass
over OptiScaler's upscaler output. What makes it interesting is where the
inputs come from: rather than synthesising depth and motion vectors, it reads
the ones the game already hands to DLSS every frame.

    feeder      game -> ReShade -> depth copy + motion-vector shader ->
                synthetic contract -> DLSS. Always DLAA, and the shader work
                is real per-frame cost.
    optiscaler  game -> OptiScaler (proxy DLL) -> the game's own DLSS inputs
                -> NR pass. Real upscaling, so a lower render resolution
                genuinely costs less to draw.

Read FPS comparisons between the two carefully: at 75% resolution OptiScaler
is drawing fewer pixels while the feeder is always at native, so part of any
gap is upscaling rather than efficiency.

REQUIREMENTS the author states:
  - RTX 50 series in the author's own testing. They note builds compiled for
    older cards exist but have not tested them - the SF/RTX40 nvngx_dlssnr
    builds this tool picks carry sm_75/86/89, and RTX 40 is confirmed working
    in the field (KCD2 on a 4060 Ti), so older cards are on: the dial is what
    makes the pass affordable there.
  - a driver shipping nvngx_dlssnr.dll (>= 616.56)
  - a D3D12 or D3D11 game that ALREADY uses DLSS. It reads that game's own
    DLSS inputs, so a game without DLSS gives it nothing to read - unless
    the game ships FSR 2/3 or XeSS: upstream OptiScaler hooks those calls
    as its input (its [Inputs] section) and runs DLSS in their place, and
    the fork's pass then sits behind that DLSS. enable_inputs() below sets
    that up; the tool puts a nvngx_dlss.dll beside it, since such a game
    has none.

Two things it does better than the feeder, beyond speed:
  - the pass runs right after the upscaler and BEFORE the interface is drawn,
    so the model never sees the HUD. The feeder processes the HUD along with
    the scene, a known limitation upstream.
  - with frame generation it runs once per RENDERED frame; generated frames
    inherit the result.

Licensing: OptiScaler is GPL-3.0. It is fetched at run time from its own
release page and never bundled here, like every other component.
"""
from __future__ import annotations

import os
import re
import shutil
import subprocess
import zipfile
from pathlib import Path

from . import log, net, sources

API = "https://api.github.com/repos/Dagherbou/OptiScaler_DLSSNR/releases/latest"
# The same page as a list. The default build reads /latest, which has one
# answer and no second chance: if that release carries something other than
# an OptiScaler package - which is exactly what happened on the fork's page
# (#364) - the whole route would refuse to install rather than take the
# release before it, the way every fork here already does.
LIST_API = ("https://api.github.com/repos/Dagherbou/OptiScaler_DLSSNR/"
            "releases?per_page=10")

# y4my4my4m's fork of the same build: multi-frame generation on RTX 40
# and its own neural-pass changes, published as development builds in .7z
# archives (issue #21). Windows' own tar.exe (bsdtar, Windows 10 1803 and later)
# unpacks 7z, so nothing is bundled for it.
FORK_API = ("https://api.github.com/repos/y4my4my4m/"
            "OptiScaler_DLSSNR_Multipass_MFG/releases?per_page=10")
FORK = "y4my4my4m"

# wilsjo2's fork runs the neural pass BEFORE super resolution instead of
# after it, over one to three passes (Passes= in OptiScaler.ini) - the
# ordering the neural-upstream route gets on the ReShade side, on the
# OptiScaler side (issue #76). Requested with one game measured, so it is
# offered and labelled as that, never chosen automatically.
PRESR_API = ("https://api.github.com/repos/wilsjo2/"
             "OptiScaler-DLSSNR-PreSR-Multipass/releases?per_page=10")
PRESR = "wilsjo2"
# The same fork's other package: every release since v0.8.3 carries an
# OptiScaler-NR-v<x>-rtx40-mfg.zip beside the standard one - the pre-SR pass
# AND RTX 40 multi-frame generation (#286). Its own entry, never a default:
# #196 and #231 were that zip landing on cards that had not asked for it.
PRESR_MFG = "wilsjo2-mfg"
# The key that fork's "before the upscaler" placement lives behind. It is
# off by default there, so choosing the build is not the same as choosing
# the behaviour it is chosen for (#81). Named here rather than written in
# the GUI's settings dict: it belongs to the build, not to a preference.
PRESR_BEFORE_SR = {"RunBeforeSR": True}

# Janblade's fork of wilsjo2's fork (#561): the same pre-SR placement and the
# same OptiScaler.ini keys, with only OptiScaler.dll changed (and, from
# 0.1.28, a test zip beside the standard one - see FORKS). Its newest
# release is often flagged pre-release; like every fork
# here the pick ignores that flag. Offered, never chosen automatically.
JANBLADE_API = ("https://api.github.com/repos/Janblade/"
                "OptiScaler-F5-DLSSNR-Multipass/releases?per_page=10")
JANBLADE = "janblade"

# The DLSS5-Feeder author's fork of wilsjo2's (CLEAN: GPL-3.0, a SHA256SUMS
# file per release, 2026-11-17). wilsjo2's package with one addition: the
# [DlssNr] keys are re-read from OptiScaler.ini while the game runs ("DLSS-NR
# live settings"), which is what the feeder 2.0.0 menu drives. Feeder
# 2.0.0's own installer defaults to it. Offered, never chosen automatically.
JLROUZIES_API = ("https://api.github.com/repos/jlrouzies-fr/"
                 "OptiScaler-DLSSNR-PreSR-Multipass/releases?per_page=10")
JLROUZIES = "jlrouzies"

# Every fork publishes on its own release page, in the same shape: pick the
# newest release that carries an OptiScaler PACKAGE (see PACKAGE_WORD - a
# release page can carry a different program of its author's, #364). The
# second item names archives to pass over.
FORKS = {
    # "_with_DLSS" carries DLSS 310 and Streamline as well; the game's own
    # copies (or this tool's) stay.
    FORK: (FORK_API, ("with_dlss",)),
    # From v0.8.3 every release carries two zips, and the optional RTX 40
    # MFG unlock sorts first. With no skip list that one went to every card
    # - an RTX 50 included - and frame generation broke on it (#196, #231).
    # The fork's own notes: "Choose the standard ZIP unless you need the
    # optional RTX 40 MFG unlock."
    PRESR: (PRESR_API, ("rtx40-mfg",)),
    PRESR_MFG: (PRESR_API, ()),
    # One zip per release until 0.1.28, which carries a second one:
    # OptiScaler-DLSSNR-F5-test-0.1.28-dxvk-reframework-<hash>.zip, a test
    # build for DXVK and REFramework setups. The shape rule in _pick_archive
    # already took the standard zip (the shorter name); named here so the
    # choice does not rest on name length alone.
    JANBLADE: (JANBLADE_API, ("-test-",)),
    # One OptiScaler-NR-v<x>.zip per release; an rtx40-mfg one is passed
    # over the way wilsjo2's is, should it ever appear.
    JLROUZIES: (JLROUZIES_API, ("rtx40-mfg",)),
}

# The inverse of a skip list: a build that exists FOR one variant takes only
# an archive carrying one of these words. A release without it is passed
# over rather than answered with the standard zip under the variant's name.
WANT = {PRESR_MFG: ("rtx40-mfg",)}

# The one card the MFG variant is for. Ada is sm_89; the unlock on anything
# else is what broke frame generation in #196 and #231.
MFG_SM = 89

# Key -> dropdown label. "" is the build the route installs by default.
BUILDS = {
    "": "Dagherbou's DLSS-NR build  -  the newest package on its release page",
    FORK: "y4my4my4m's fork  -  multi-frame generation on RTX 40, development builds",
    PRESR: "wilsjo2's fork  -  neural rendering before the upscaler, "
           "1-3 passes",
    PRESR_MFG: "wilsjo2's fork + RTX 40 MFG  -  the same pass with "
               "multi-frame generation, RTX 40 cards only",
    JANBLADE: "Janblade's fork  -  a fork of wilsjo2's, neural rendering "
              "before the upscaler",
    JLROUZIES: "jlrouzies' fork  -  wilsjo2's, with neural-rendering settings "
               "applied while the game runs",
}


def is_presr(build: str) -> bool:
    """wilsjo2's packages and Janblade's fork of them: all run the pass
    before the upscaler."""
    return build in (PRESR, PRESR_MFG, JANBLADE, JLROUZIES)


def card_refusal(build: str, sm: int | None) -> str:
    """Why this build must not go onto this card, or "".

    Only the MFG variant has a card: the unlock is for RTX 40 and on an
    RTX 50 it broke frame generation (#196, #231). An unknown card is not
    refused - there is nothing to say it is the wrong one.
    """
    if build != PRESR_MFG or sm is None or sm == MFG_SM:
        return ""
    return ("The RTX 40 MFG package unlocks multi-frame generation on RTX 40 "
            "cards only. On an RTX 50 it broke frame generation (#196, #231); "
            "on other cards it has not been tried. "
            "Choose \"wilsjo2's fork\" in 'optiscaler build' for the same "
            "neural pass without it.")

# Insert opens OptiScaler's own overlay (0x2D / VK_INSERT).
OVERLAY_KEY = "Insert"

MAIN_DLL = "OptiScaler.dll"
FORWARDER = "nvngx.dll_dlssnr.dll"
INI = "OptiScaler.ini"
BACKUP_SUFFIX = ".dlss5-autopilot-backup"

# Names a game's loader will pick up. OptiScaler's setup offers exactly these.
# dxgi suits most D3D12 titles; the rest exist for games that do not load dxgi
# early enough, or that ship their own dxgi.dll already.
PROXY_NAMES = ("dxgi.dll", "winmm.dll", "version.dll", "dbghelp.dll",
               "d3d12.dll", "wininet.dll", "winhttp.dll")
DEFAULT_PROXY = "dxgi.dll"

PROXY_HELP = {
    "dxgi.dll": "default - works for most D3D12 and D3D11 games",
    "winmm.dll": "when the game ships its own dxgi.dll, or dxgi does nothing",
    "version.dll": "another loader hook; try after winmm",
    "dbghelp.dll": "loads very early - some Unreal Engine titles need this",
    "d3d12.dll": "D3D12 only, and only if dxgi is already taken",
    "wininet.dll": "last resort for games that load none of the above",
    "winhttp.dll": "last resort for games that load none of the above",
}

# Left behind by OptiScaler releases before 0.9. Its setup script flags these
# as conflicting with the current version and advises removing them.
LEGACY_FILES = ("nvapi64.dll", "nvngx.dll", "OptiScaler.asi",
                "Remove OptiScaler.bat", "Remove_OptiScaler.bat")

# Debug symbols and import libraries the fork's archive carries; a game
# folder has no use for them.
SKIP_SUFFIXES = {".pdb", ".exp", ".lib"}

# The setup scripts do by hand what this tool does itself. From v0.10.3.3
# wilsjo2's package also carries SHA256SUMS.txt (a list of its own files)
# and a 0-byte "!! EXTRACT ALL FILES TO GAME FOLDER !!" - instructions for
# people unpacking by hand, which a game folder has no use for.
SKIP = {"setup_windows.bat", "setup_linux.sh", "SHA256SUMS.txt"}


def skipped(name: str) -> bool:
    """Is this package file left out of the game folder? The install's
    copy loop and the preview's list both ask here."""
    return (name in SKIP or name.startswith("!")
            or Path(name).suffix.lower() in SKIP_SUFFIXES)


# What a drive keeps free beyond a package's own files - the line
# _raise_if_full already calls a full drive.
ROOM_MARGIN = 64 << 20


def _need_room(where: Path, need: int) -> None:
    """Refuse before the first write when `where`'s drive cannot take
    `need` bytes. wilsjo2's v0.10.3.3 package unpacks to 1.95 GB (the
    OptiScaler/nvfp4 models alone are 1.1 GB): once in the cache, beside
    its 1.13 GB zip, and again in every game folder it goes into. A copy
    that dies half-way has already moved the game's own files aside."""
    try:
        free = shutil.disk_usage(where).free
    except OSError:
        return
    if free < need + ROOM_MARGIN:
        raise OSError(28, "No space left on device", str(where))

# What an OptiScaler package's archive is called, on all three release pages:
# OptiScaler-DLSSNR-v0.2.0.zip, OptiScaler-NR-v0.8.5.zip,
# OptiScaler_v10.0.0-dev-fork-y4my4my4m-v4_20260905.7z. A fork's release page
# is not only for this package - on 2026-09-20 wilsjo2 published
# display-filter-v0.2.0-preview there, an unrelated 31 MB tool with no
# OptiScaler.dll in it, and "the newest release that carries an archive"
# installed that into people's game folders instead (#364). A release whose
# archives are all something else is not this component's release; the one
# before it is.
PACKAGE_WORD = "optiscaler"


def is_package_tag(tag: str) -> bool:
    """Does a RECORDED version look like an OptiScaler release of ours?

    A manifest records the release tag, never the archive name, and no tag
    on any of the three pages carries the word "optiscaler": they are
    v0.2.0-dlssnr, v0.8.5, v10.0.0-dev-fork-y4my4my4m-v4 - and "nightly",
    which y4my4my4m really does publish real packages under, and which
    older builds of this tool installed from. So: a version, or one of the
    tags known to be ours, is not judged; neither is an unrecorded one.
    display-filter-v0.2.0-preview is none of those, and it is the package a
    folder should never have been set up with (#364).

    This is a guess about a name, so it only ever ADDS a sentence to a
    verdict that has already been decided from the folder itself.
    """
    t = str(tag or "").strip().lower()
    return not t or t in ("nightly", "?") or bool(re.match(r"^v?\d", t))


def _pick_archive(assets, skip, want=()) -> dict | None:
    """The one package to install out of a release's assets.

    A release that carries a single archive is not a choice. When it
    carries several, the skip list names the variants - but a variant
    renamed upstream walks straight past a name match, and that is exactly
    how every card ended up with the RTX 40 MFG package (#196, #231). So
    the shape decides as well: a variant is the standard package's name
    with something added to it, which makes the shortest name the standard
    one. What the release carried and what was chosen go into the log, so a
    rename upstream reads as a line there instead of as a broken install.
    """
    arcs = [a for a in (assets or [])
            if str(a.get("name", "")).lower().endswith((".7z", ".zip"))]
    if not arcs:
        return None
    package = [a for a in arcs
               if PACKAGE_WORD in str(a.get("name", "")).lower()]
    if not package:
        # Something else published on the same release page (#364). Say so,
        # and let the caller move on to the release before this one.
        log.write("OptiScaler: this release carries "
                  + ", ".join(str(a.get("name", "")) for a in arcs)
                  + " - no OptiScaler package among them, skipping it", "warn")
        return None
    arcs = package
    if want:
        # A build that exists for one variant: that archive or nothing. The
        # skip list's "names moved, take them all" fallback below would put
        # the standard zip in under the variant's name.
        wanted = sorted((a for a in arcs
                         if any(w in str(a.get("name", "")).lower()
                                for w in want)),
                        key=lambda a: (len(a.get("name", "")),
                                       a.get("name", "")))
        if not wanted:
            log.write("OptiScaler: this release carries "
                      + ", ".join(str(a.get("name", "")) for a in arcs)
                      + " - none of them is the " + "/".join(want)
                      + " package, skipping it", "warn")
            return None
        log.write("OptiScaler: this release carries "
                  + ", ".join(str(a.get("name", "")) for a in arcs)
                  + " - installing " + wanted[0].get("name", ""))
        return wanted[0]
    kept = [a for a in arcs
            if not any(x in a.get("name", "").lower() for x in skip or ())]
    if not kept:
        # Every archive matched the skip list - the names moved under us.
        # The shape rule still has an answer; refusing to install has none.
        log.write("OptiScaler: every archive in this release looks like a "
                  "variant (" + ", ".join(str(a.get("name", "")) for a in arcs)
                  + ") - the names upstream have changed", "warn")
        kept = list(arcs)
    if len(kept) > 1:
        # The shape rule holds only between names that are the same package
        # with something added: OptiScaler-NR-v0.8.4.zip and
        # OptiScaler-NR-v0.8.4-rtx40-mfg.zip. Against an unrelated archive -
        # a symbols zip, a Linux build - "shortest" picks the wrong one, so
        # the release's own order wins unless the shortest name really is
        # the stem of every other.
        order = sorted(kept, key=lambda a: (len(a.get("name", "")),
                                            a.get("name", "")))
        stem = order[0].get("name", "").rsplit(".", 1)[0].lower()
        if stem and all(a.get("name", "").lower().startswith(stem)
                        for a in order[1:]):
            kept = order
        log.write("OptiScaler: this release carries "
                  + ", ".join(str(a.get("name", "")) for a in arcs)
                  + " - installing " + kept[0].get("name", ""))
    return kept[0]


def resolve(build: str = "") -> tuple[str, str]:
    """(tag, archive url) of the newest OptiScaler + DLSS-NR build.

    `build` is a key of BUILDS. Goes through the shared cached fetcher, so
    this route survives GitHub's anonymous rate limit the same way every
    other component does - a stale cached answer beats refusing to install.
    """
    if build in FORKS:
        api, skip_names = FORKS[build]
        want = WANT.get(build, ())
        rels = sources.json_or_html(api)
        rels = [r for r in (rels if isinstance(rels, list) else [])
                if not r.get("draft") and r.get("tag_name") != "nightly"]
        # GitHub orders by creation time and a fork's releases share one; the
        # "nightly" tag never changes, so its archive would be cached once
        # under that name and never refreshed.
        rels.sort(key=lambda r: r.get("published_at") or "", reverse=True)
        for rel in rels:
            a = _pick_archive(rel.get("assets", []), skip_names, want)
            if a:
                return rel.get("tag_name", "?"), a["browser_download_url"]
        if want:
            raise RuntimeError(
                "No release on wilsjo2's page carries the "
                + "/".join(want) + " package any more. Choose \""
                + BUILDS[PRESR].split("  -  ")[0]
                + "\" in 'optiscaler build' for the standard one.")
        raise RuntimeError(f"{build}'s OptiScaler fork has no release "
                           f"carrying an OptiScaler package (.7z or .zip).")
    if build:
        raise ValueError(f"unknown OptiScaler build {build!r}")
    rel = sources.json_or_html(API)
    # The same rule the forks go through, so resolve() and archive_name()
    # cannot pick different packages out of one release.
    a = _pick_archive(rel.get("assets", []), ())
    if a:
        return rel.get("tag_name", "?"), a["browser_download_url"]
    for older in _older_releases():
        if older.get("tag_name") == rel.get("tag_name"):
            continue                    # the one /latest just answered with
        a = _pick_archive(older.get("assets", []), ())
        if a:
            return older.get("tag_name", "?"), a["browser_download_url"]
    raise RuntimeError("No release on the OptiScaler DLSS-NR page carries "
                       "an OptiScaler package (.zip).")


def _older_releases() -> list:
    """The release page as a list, newest first, or [] - never raises.

    Only reached when the newest release holds no package of ours: the
    normal path is one /latest request, and this must not turn a working
    install into an error of its own.
    """
    try:
        rels = sources.json_or_html(LIST_API)
    except Exception:
        return []
    rels = [r for r in (rels if isinstance(rels, list) else [])
            if isinstance(r, dict) and not r.get("draft")]
    rels.sort(key=lambda r: r.get("published_at") or "", reverse=True)
    return rels


def archive_name(build: str = "") -> str:
    """The archive this build would install, from the cache alone, or "".

    The preview needs to know which package it is about to describe without
    making a request: two forks publish archives whose names start the same
    way, so a cache holding both cannot be told apart by pattern.
    """
    api = FORKS[build][0] if build in FORKS else API
    data = sources.cached_json(api)
    rels = data if isinstance(data, list) else [data] if data else []
    rels = [r for r in rels if isinstance(r, dict) and not r.get("draft")
            and r.get("tag_name") != "nightly"]
    rels.sort(key=lambda r: r.get("published_at") or "", reverse=True)
    skip = FORKS[build][1] if build in FORKS else ()
    want = WANT.get(build, ())
    for rel in rels:
        # The same choice resolve() makes, so the preview names the package
        # the install will actually fetch.
        a = _pick_archive(rel.get("assets", []), skip, want)
        if a:
            # The name it is cached under: the tag and the asset's own
            # name together, as the download saves it.
            return _archive_name(rel.get("tag_name", "?"),
                                 a["browser_download_url"])
    return ""


def _tar_exe() -> Path:
    return Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32" / "tar.exe"


def _seven_zr_extract(archive: Path, dest: Path, flags: int) -> bool:
    """Unpack with 7-Zip's one-file 7zr.exe, fetched for this. True if it did.

    The last resort after an installed 7-Zip and tar.exe. "Install 7-Zip"
    was the answer to #93 and #87 alike - a second program to find and set
    up, for a tool whose point is that it does that part itself.
    """
    urls, want = sources.SEVEN_ZR
    for url in urls:
        try:
            exe = net.download(url, "7zr.exe")
            if net.sha256(exe) != want:
                # Not the build that was pinned: never run it, and do not
                # keep it for next time either.
                exe.unlink(missing_ok=True)
                continue
            r = subprocess.run([str(exe), "x", str(archive), f"-o{dest}", "-y"],
                               capture_output=True, text=True, encoding="utf-8", errors="replace", creationflags=flags)
            _raise_if_full(r, dest)
            return r.returncode == 0
        except Exception as e:
            if net.is_disk_full(e):
                raise
            continue
    return False


# What 7-Zip and bsdtar print when the drive is full. They report it in a
# return code, so nothing upstream could tell it from a broken archive, and
# the advice given was "install 7-Zip" to someone out of space.
_FULL_WORDS = ("not enough space on the disk", "no space left on device")


def _raise_if_full(r, dest: Path) -> None:
    if r.returncode == 0:
        return
    text = ((r.stdout or "") + (r.stderr or "")).lower()
    # 7-Zip prints Windows' own message, in the language Windows is in, so
    # the words alone miss most of the world: a nearly empty drive says it.
    try:
        low = shutil.disk_usage(dest if dest.exists() else dest.parent).free < (64 << 20)
    except OSError:
        low = False
    if low or any(w in text for w in _FULL_WORDS):
        raise OSError(28, "No space left on device", str(dest))


def _seven_zip() -> Path | None:
    """7-Zip, if this machine has it. Issue #93.

    Windows ships tar.exe (bsdtar) from 1803 on, and this tool used it for
    .7z - but Microsoft's build has no LZMA in it, so on some machines it
    unpacks nothing and says "LZMA codec is unsupported". Whether it works
    is a property of the Windows build, which is not something a person can
    be asked about, so try the real thing first where it exists.
    """
    for c in (shutil.which("7z"), shutil.which("7za"), shutil.which("7zr"),
              r"C:\Program Files\7-Zip\7z.exe",
              r"C:\Program Files (x86)\7-Zip\7z.exe"):
        if c and Path(c).is_file():
            return Path(c)
    return None


def extract_7z(archive: Path, dest: Path) -> None:
    """Unpack a .7z into dest: 7-Zip if it is here, else Windows' tar.exe."""
    dest.mkdir(parents=True, exist_ok=True)
    flags = getattr(subprocess, "CREATE_NO_WINDOW", 0)

    sz = _seven_zip()
    if sz is not None:
        r = subprocess.run([str(sz), "x", str(archive), f"-o{dest}", "-y"],
                           capture_output=True, text=True, encoding="utf-8", errors="replace", creationflags=flags)
        _raise_if_full(r, dest)
        if r.returncode == 0:
            return
        seven_err = (r.stderr or r.stdout).strip()[-300:]
    else:
        seven_err = ""

    tar = _tar_exe()
    if not tar.is_file():
        if _seven_zr_extract(archive, dest, flags):
            return
        raise RuntimeError(
            f"{archive.name} is a .7z archive and there is nothing here to "
            f"open it: no 7-Zip, and this Windows has no tar.exe either "
            f"(Windows 10 1803 and later ship one at {tar}). Install 7-Zip "
            f"and run the install again."
            + (f"\n\n7-Zip said: {seven_err}" if seven_err else ""))
    r = subprocess.run([str(tar), "-xf", str(archive), "-C", str(dest)],
                       capture_output=True, text=True, encoding="utf-8", errors="replace", creationflags=flags)
    _raise_if_full(r, dest)
    if r.returncode != 0 and _seven_zr_extract(archive, dest, flags):
        return
    if r.returncode != 0:
        err = (r.stderr or r.stdout).strip()[-300:]
        hint = ""
        if "lzma" in err.lower() or "unsupported" in err.lower():
            # The exact failure #93 reported, and the answer is not obvious
            # from the message Windows gives.
            hint = ("\n\nWindows' own tar.exe is built without LZMA, so it "
                    "cannot open a .7z on this machine, and 7-Zip's own small "
                    "unpacker could not be fetched either. Install 7-Zip "
                    "(7-zip.org) and run the install again - it is used "
                    "first when it is there.")
        raise RuntimeError(f"tar.exe could not unpack {archive.name}: "
                           f"{err}{hint}")


def _unpacked(archive: Path) -> Path:
    """The archive's files in a folder under the cache, unpacked once."""
    out = net.cache_dir() / "unpacked" / archive.stem
    if out.is_dir() and any(out.iterdir()):
        return _top(out)
    # Into a side folder first: an extraction that dies half-way must not
    # be taken for a complete one on the next install.
    tmp = out.with_name(out.name + ".part")
    shutil.rmtree(tmp, ignore_errors=True)
    shutil.rmtree(out, ignore_errors=True)
    if archive.suffix.lower() != ".7z":
        # A .7z cannot be listed without unpacking it; _raise_if_full
        # reads the failure afterwards instead.
        try:
            with zipfile.ZipFile(archive) as zf:
                need = sum(i.file_size for i in zf.infolist())
        except (OSError, zipfile.BadZipFile, ValueError):
            need = 0
        _need_room(net.cache_dir(), need)
    try:
        if archive.suffix.lower() == ".7z":
            extract_7z(archive, tmp)
            net.refuse_links(tmp)
        else:
            net.unzip_inside(archive, tmp)
    except net.OutsideError:
        shutil.rmtree(tmp, ignore_errors=True)
        raise
    tmp.rename(out)
    return _top(out)


def _top(root: Path) -> Path:
    """The folder holding the files: an archive wrapped in one directory
    is unwrapped, so OptiScaler.dll is found where the proxy rename looks."""
    entries = list(root.iterdir())
    if len(entries) == 1 and entries[0].is_dir():
        return entries[0]
    return root


def _archive_name(tag: str, url: str) -> str:
    """The cache name of one release archive.

    The asset's own name is part of it. Named by the tag alone, two archives
    of one release shared a cache entry (and an unpacked folder), so the
    RTX 40 MFG zip already downloaded for v0.8.4 would have been served again
    after the pick moved to the standard one (#196).
    """
    ext = ".7z" if url.lower().endswith(".7z") else ".zip"
    stem = url.rsplit("/", 1)[-1]
    stem = stem[:-len(ext)] if stem.lower().endswith(ext) else stem
    stem = re.sub(r"[^A-Za-z0-9._-]+", "_", stem)[:80] or "archive"
    return f"OptiScaler-DLSSNR-{tag}-{stem}{ext}"


def is_optiscaler(path: Path) -> bool:
    """Is this DLL OptiScaler wearing a different name?

    OptiScaler's own setup answers this by reading the PE version resource's
    OriginalFilename, which stays "OptiScaler.dll" whatever the file is called.
    Version resources are UTF-16, so looking for the name in that encoding
    finds it without a full resource walk.

    It matters because an OptiScaler already installed as winmm.dll would load
    alongside a second copy installed as dxgi.dll, and the two fight.
    """
    try:
        if not path.is_file() or path.stat().st_size < (1 << 20):
            return False
        return MAIN_DLL.encode("utf-16-le") in path.read_bytes()
    except OSError:
        return False


def find_existing(exe_dir: Path, ignore: str = "") -> list[Path]:
    """Any OptiScaler already installed here, under whatever proxy name."""
    return [exe_dir / n for n in PROXY_NAMES
            if n.lower() != ignore.lower() and is_optiscaler(exe_dir / n)]


def find_legacy(exe_dir: Path) -> list[Path]:
    """Pre-0.9 OptiScaler leftovers its setup warns about."""
    return [exe_dir / n for n in LEGACY_FILES if (exe_dir / n).exists()]


def suggest_proxy(exe_dir: Path, avoid=()) -> str:
    """A proxy name that is not already taken by something else.

    A game shipping its own dxgi.dll (an ENB, a DXVK build, its own wrapper)
    would have it replaced. Backups make that reversible, but stepping aside
    is better than relying on the undo. `avoid` holds names something else
    of this install needs (the person's own frame generation files, #370).
    """
    skip = {str(n).lower() for n in avoid}
    for name in PROXY_NAMES:
        if name.lower() in skip:
            continue
        p = exe_dir / name
        if not p.exists() or is_optiscaler(p):
            return name
    return DEFAULT_PROXY


def install(exe_dir: Path, proxy: str = DEFAULT_PROXY, dl=None, log=None,
            backup=None, release: tuple[str, str] | None = None) -> list[str]:
    """Extract OptiScaler into the game folder under the chosen proxy name.

    `backup(path)` is called before anything existing is overwritten, so the
    caller can record it in the install manifest and put it back on uninstall.
    `release` is an already-resolved (tag, url); pass it when the caller has
    looked the release up, so one install does not spend two API requests
    against a 60-per-hour allowance.
    Returns the relative paths written.
    """
    log = log or (lambda *_: None)
    dl = dl or (lambda url, name: net.download(url, name))
    if proxy not in PROXY_NAMES:
        raise ValueError(f"{proxy} is not a proxy name OptiScaler supports.")

    written: list[str] = []

    def _keep(target: Path) -> None:
        """Preserve an existing file, through the caller's manifest if given."""
        if not target.is_file():
            return
        if backup is not None:
            backup(target)
            return
        bak = target.with_name(target.name + BACKUP_SUFFIX)
        if not bak.exists():
            try:
                shutil.copy2(target, bak)
                written.append(str(bak.relative_to(exe_dir)).replace("\\", "/"))
            except OSError:
                pass

    tag, url = release if release else resolve()
    log(f"      OptiScaler DLSS-NR {tag}")
    z = dl(url, _archive_name(tag, url))

    src_root = _unpacked(z)
    members = sorted(p for p in src_root.rglob("*") if p.is_file())
    # The same test the copy loop below makes: only a root-level OptiScaler.dll
    # is the one renamed to the proxy, so a copy in a subfolder is not it.
    if not any(p.relative_to(src_root).as_posix() == MAIN_DLL for p in members):
        # Nothing is moved aside and nothing is written unless the archive
        # really is OptiScaler. Without this the fork's display-filter
        # package unpacked into the game folder - display_filter.exe, a
        # 42 MB runtime and four markdown files - and the log still said
        # "installed as dxgi.dll" (#364). What it held goes into the
        # message: that names the upstream change instead of describing it
        # as a broken install.
        # Programs first, then the rest: a sample that leads with four
        # markdown files buries the one name that explains what this is.
        names = sorted({p.name for p in members},
                       key=lambda n: (Path(n).suffix.lower()
                                      not in (".exe", ".dll"), n.lower()))
        held = ", ".join(names[:6]) or "nothing"
        raise RuntimeError(
            f"The release {tag} carries no {MAIN_DLL} - it holds {held}, so "
            f"it is not an OptiScaler build. Pick another 'optiscaler build' "
            f"under settings, or try again later.")

    # Room for the whole package before anything is moved aside: files it
    # overwrites give their space back.
    need = 0
    for src in members:
        member = src.relative_to(src_root).as_posix()
        if skipped(src.name):
            continue
        target = exe_dir / (proxy if member == MAIN_DLL else member)
        try:
            need += src.stat().st_size - (target.stat().st_size if target.is_file() else 0)
        except OSError:
            pass
    _need_room(exe_dir, max(need, 0))

    # A copy under a different name would load alongside this one. OptiScaler's
    # own setup only warns; since we can undo it, move it aside properly.
    for other in find_existing(exe_dir, ignore=proxy):
        _keep(other)
        try:
            other.unlink()
            log(f"      moved aside {other.name} - it is also OptiScaler, and "
                f"two copies conflict")
        except OSError:
            log(f"      WARNING: {other.name} is also OptiScaler but is locked; "
                f"remove it by hand or the two will fight")

    for old in find_legacy(exe_dir):
        _keep(old)
        try:
            old.unlink()
            log(f"      moved aside {old.name} (pre-0.9 OptiScaler leftover)")
        except OSError:
            pass

    for src in members:
        member = src.relative_to(src_root).as_posix()
        if skipped(src.name):
            continue
        # OptiScaler.dll has to carry whatever name the game will load.
        rel = proxy if member == MAIN_DLL else member
        target = exe_dir / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        _keep(target)          # someone may have a tuned OptiScaler.ini
        shutil.copyfile(src, target)
        written.append(rel)

    log(f"      OptiScaler.dll installed as {proxy}")
    # wilsjo2's package dropped the forwarder in v0.10 ("No NR helper DLL is
    # required"), so the line is said only when one went in.
    if FORWARDER in written:
        log(f"      {FORWARDER} placed - the model refuses calls from a module "
            f"whose path does not contain 'nvngx.dll'")
    return written


# The fork's [DlssNr] section (Config.cpp reads it case-insensitively). Only
# the handful worth a control are surfaced; the rest stay on the overlay.
NR_SECTION = "DlssNr"
# The diagnosis reads OptiScaler.log, and whether one exists is a setting
# that differs between builds: y4my4my4m ships `LogToFile=auto`, which is
# false, so a working install had no evidence at all and was answered "it
# never loaded" (#110). Level 2 is Info - enough for the rules here, and
# not the trace-level firehose that costs frames.
LOG_SECTION = "Log"
LOG_VALUES = {"LogToFile": "true", "LogLevel": "2"}
# OptiScaler's own update check compares the fork's version with mainline
# OptiScaler's releases, which have no neural rendering at all, and nags
# "Update available: v0.9.4 (current 0.7.6)" - following it would remove
# the very thing this route installs (#51).
HOTFIX_SECTION = "Hotfix"
HOTFIX_VALUES = {"CheckForUpdate": "false"}
# [DlssNr] Preset, as wilsjo2's v0.10.3.3 OptiScaler.ini documents it. 0-2
# pick the model inside nvngx_dlssnr.dll: 0 its default, 1 Original, 2
# Optimized (the smaller FP8 model of NR 310.9.16.0). 3 is documented
# nowhere since and is no longer offered. The rest exist in wilsjo2's
# package only (NR_PRESET_SM): INT8 and NVFP4 run on the kernels and weights
# in its OptiScaler/nvfp4 folder, without nvngx_dlssnr.dll; FP8 2x/3x
# pass-in-one go through NVIDIA's runtime with packaged weights, so they
# need nvngx_dlssnr.dll like 1 and 2.
NR_PRESETS = {0: "Default", 1: "Original", 2: "Optimized",
              25: "INT8", 27: "INT8 alternate training",
              26: "INT8 2 passes in one", 28: "INT8 2 passes in one, alternate training",
              23: "FP8 2 passes in one", 24: "FP8 3 passes in one",
              4: "NVFP4", 21: "NVFP4 2 passes in one", 22: "NVFP4 3 passes in one"}
# The lowest card each of those runs on: INT8 RTX 30 (sm_86), FP8 RTX 40
# (sm_89), NVFP4 RTX 50 (sm_120). Not listed: any card the runtime takes.
NR_PRESET_SM = {25: 86, 26: 86, 27: 86, 28: 86, 23: 89, 24: 89,
                4: 120, 21: 120, 22: 120}


def nr_presets(build: str, sm: int | None) -> dict[int, str]:
    """The presets worth offering for this build on this card. An unknown
    card gets only the runtime's own: nothing says the rest would run."""
    own = build in (PRESR, PRESR_MFG)
    return {k: v for k, v in NR_PRESETS.items()
            if k not in NR_PRESET_SM
            or (own and sm is not None and sm >= NR_PRESET_SM[k])}
NR_STYLES = {0: "Standard", 1: "Natural", 2: "Cinematic"}
# The pre-SR forks (wilsjo2, Janblade) run the model again on its own output:
# [DlssNr] Passes, clamped 1-3 there (#957). 0 is "auto": 1 is written on those
# builds, so a 3 kept in OptiScaler.ini from an earlier install does not stay.
# Each pass is a whole pass: 2x costs about twice the model time, 3x three
# times.
NR_PASSES = {0: "auto", 2: "2x", 3: "3x"}
NR_SCALE_MIN, NR_SCALE_MAX = 25, 100
# Where the dial pays off. At 100% the pass costs about half your fps; the
# author's note is that cost falls with the square, so 75% is roughly half
# the cost and 50% a quarter, while the frame itself stays at full detail.
NR_SCALE_DEFAULT = 75


def _ini_set(text: str, section: str, values: dict[str, str]) -> str:
    """Set keys inside one ini section, creating the section if needed.

    Lines outside the section are untouched, comments included, so a tuned
    OptiScaler.ini keeps everything the user put in it.
    """
    lines = text.splitlines()
    start = end = None
    for i, line in enumerate(lines):
        s = line.strip()
        if s.startswith("[") and s.endswith("]"):
            if start is not None and end is None:
                end = i
            if s[1:-1].lower() == section.lower():
                start = i
    if start is None:
        if lines and lines[-1].strip():
            lines.append("")
        lines.append(f"[{section}]")
        lines += [f"{k}={v}" for k, v in values.items()]
        return "\n".join(lines) + "\n"
    if end is None:
        end = len(lines)
    pending = dict(values)
    for i in range(start + 1, end):
        s = lines[i].strip()
        if not s or s[0] in ";#" or "=" not in s:
            continue
        k = s.split("=", 1)[0].strip()
        for want in list(pending):
            if want.lower() == k.lower():
                lines[i] = f"{want}={pending.pop(want)}"
    insert_at = end
    while insert_at > start + 1 and not lines[insert_at - 1].strip():
        insert_at -= 1
    for k, v in pending.items():
        lines.insert(insert_at, f"{k}={v}")
        insert_at += 1
    return "\n".join(lines) + "\n"


def _ini_get(text: str, section: str, key: str) -> str | None:
    """The value of `key` in `section`, or None when it is not there.

    Case-insensitive on both names, the way OptiScaler reads its ini.
    """
    inside = False
    for line in text.splitlines():
        s = line.strip()
        if s.startswith("[") and s.endswith("]"):
            inside = s[1:-1].lower() == section.lower()
            continue
        if not inside or not s or s[0] in ";#" or "=" not in s:
            continue
        k, v = s.split("=", 1)
        if k.strip().lower() == key.lower():
            return v.strip()
    return None


def _log_values(text: str) -> dict[str, str]:
    """The [Log] keys to write: only what is needed to get a log at all.

    enable_nr runs on every install and every autotune step. Forcing
    LogLevel=2 each time undid a person who had set it (0 to save frames,
    or a trace level for a bug report). LogToFile has to end up true - the
    diagnosis has nothing to read otherwise (#110) - and LogLevel is only
    given a value where there is none, or where the build left it on auto.
    """
    out: dict[str, str] = {}
    if (_ini_get(text, LOG_SECTION, "LogToFile") or "").lower() != "true":
        out["LogToFile"] = LOG_VALUES["LogToFile"]
    if (_ini_get(text, LOG_SECTION, "LogLevel") or "auto").lower() == "auto":
        out["LogLevel"] = LOG_VALUES["LogLevel"]
    return out


def _fmt(v) -> str:
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, float):
        return f"{v:.2f}".rstrip("0").rstrip(".") if v != int(v) else f"{v:.1f}"
    return str(v)


def enable_nr(exe_dir: Path, log=None, settings: dict | None = None) -> None:
    """Turn neural rendering on in OptiScaler.ini and apply the chosen dials.

    Only the keys given are written; everything else in the file - including
    keys the user tuned in the [DlssNr] section - is left exactly as it was.
    The overlay stays the authority for the rest.
    """
    log = log or (lambda *_: None)
    p = exe_dir / INI
    values = {"Enabled": "true"}
    for k, v in (settings or {}).items():
        values[k] = _fmt(v)
    try:
        text = p.read_text(encoding="utf8", errors="replace") if p.is_file() else ""
        # An older release of this tool wrote the section in capitals. The
        # reader does not mind, but two spellings in one file are confusing.
        text = text.replace("[DLSSNR]", f"[{NR_SECTION}]")
        text = _ini_set(text, NR_SECTION, values)
        # Without this the diagnosis has nothing to read on the builds that
        # default it off, and says the install never loaded (#110).
        logv = _log_values(text)
        if logv:
            text = _ini_set(text, LOG_SECTION, logv)
        text = _ini_set(text, HOTFIX_SECTION, dict(HOTFIX_VALUES))
        p.write_text(text, encoding="utf8")
        log(f"      OptiScaler.ini: [{NR_SECTION}] "
            + ", ".join(f"{k}={v}" for k, v in values.items()))
        if logv:
            log(f"      OptiScaler.ini: [{LOG_SECTION}] "
                + ", ".join(f"{k}={v}" for k, v in logv.items())
                + " - 'did it work?' reads that log")
        log(f"      OptiScaler.ini: [{HOTFIX_SECTION}] CheckForUpdate=false - "
            f"its update notice compares with mainline OptiScaler, which "
            f"has no neural rendering")
        from . import reshade_ini
        key = reshade_ini.overlay_key_name(OVERLAY_KEY)
        log(f"      if it does not come on, press {key} in game and "
            f"tick it under DLSS Neural Rendering")
    except OSError:
        log("      could not write OptiScaler.ini")


# Frame generation, on any card. OptiScaler's zip ships AMD's FSR 3.1 frame
# generation libraries (amd_fidelityfx_loader_dx12.dll +
# amd_fidelityfx_framegeneration_dx12.dll, in OptiScaler/), so three keys
# turn it on with nothing else to download: the upscaler OptiScaler already
# runs is the input, FSR FG is the output. That is one generated frame per
# rendered one (2x) and it works on RTX 20/30/40 as well as 50; NVIDIA's
# multi-frame generation (3x/4x) is RTX 50 hardware and is not this.
# HUDFix is what the ini itself asks for with the upscaler as input: without
# it the HUD is generated along with the frame and text ghosts.
FG_SECTION = "FrameGen"
FG_VALUES = {"Enabled": "true", "FGInput": "upscaler", "FGOutput": "fsrfg"}
FG_HUD = {"HUDFix": "true"}
FG_LIBS = ("OptiScaler/amd_fidelityfx_loader_dx12.dll",
           "OptiScaler/amd_fidelityfx_framegeneration_dx12.dll")


def set_overlay_key(exe_dir: Path, vk: int, log=None) -> None:
    """Bind OptiScaler's overlay to a virtual-key code ([Menu] ShortcutKey).

    Its default is Insert, and a keyboard without one has no way into the
    overlay at all - which is where neural rendering is switched on (#88).
    The ini wants hex, and "auto" means the default.
    """
    if not vk:
        return
    log = log or (lambda *_: None)
    p = exe_dir / INI
    try:
        text = p.read_text(encoding="utf8", errors="replace") if p.is_file() else ""
        p.write_text(_ini_set(text, "Menu", {"ShortcutKey": f"0x{int(vk):02X}"}),
                     encoding="utf8")
        log(f"      OptiScaler.ini: [Menu] ShortcutKey=0x{int(vk):02X}")
    except OSError:
        log("      could not write the overlay key into OptiScaler.ini")


def set_fps_cap(exe_dir: Path, cap: int, log=None) -> None:
    """[Framerate] FramerateLimit: frames per second (through Reflex where
    the game has it), or "auto" - OptiScaler's own default, no cap - for 0."""
    log = log or (lambda *_: None)
    v = str(cap) if isinstance(cap, int) and not isinstance(cap, bool) and cap > 0 else "auto"
    p = exe_dir / INI
    try:
        text = p.read_text(encoding="utf8", errors="replace") if p.is_file() else ""
        p.write_text(_ini_set(text, "Framerate", {"FramerateLimit": v}), encoding="utf8")
        log(f"      OptiScaler.ini: [Framerate] FramerateLimit={v}")
    except OSError:
        log("      could not write the frame cap into OptiScaler.ini")


# wilsjo2's RTX 40 MFG package carries the unlock, and its OptiScaler.ini
# ships it switched off ("[DLSSG] AdaMfgUnlock=false"; docs/RTX40-MFG.md:
# "The runtime toggle still defaults off"). Choosing the package is choosing
# the unlock (#286), the same way choosing the pre-SR build is choosing its
# placement (#81).
MFG_SECTION, MFG_VALUES = "DLSSG", {"AdaMfgUnlock": "true"}


def enable_mfg_unlock(exe_dir: Path, log=None) -> bool:
    """Switch the RTX 40 MFG unlock on in OptiScaler.ini. False when unwritable."""
    log = log or (lambda *_: None)
    p = exe_dir / INI
    try:
        text = p.read_text(encoding="utf8", errors="replace") if p.is_file() else ""
        p.write_text(_ini_set(text, MFG_SECTION, MFG_VALUES), encoding="utf8")
        log(f"      OptiScaler.ini: [{MFG_SECTION}] AdaMfgUnlock=true - the RTX 40 "
            f"multi-frame generation unlock, read when the game starts")
        return True
    except OSError:
        log("      could not write OptiScaler.ini")
        return False


def enable_fg(exe_dir: Path, log=None) -> bool:
    """Turn FSR 3.1 frame generation on in OptiScaler.ini (D3D12 only).

    Returns False, and writes nothing, when the frame-generation libraries
    are not beside OptiScaler - an older or trimmed build.
    """
    log = log or (lambda *_: None)
    missing = [n for n in FG_LIBS if not (exe_dir / n).is_file()]
    if missing:
        log(f"      frame generation skipped: OptiScaler build without "
            f"{missing[0].split('/')[-1]}")
        return False
    p = exe_dir / INI
    try:
        text = p.read_text(encoding="utf8", errors="replace") if p.is_file() else ""
        text = _ini_set(text, FG_SECTION, FG_VALUES)
        text = _ini_set(text, "OptiFG", FG_HUD)
        p.write_text(text, encoding="utf8")
        log(f"      OptiScaler.ini: [{FG_SECTION}] Enabled=true, "
            f"FGInput=upscaler, FGOutput=fsrfg; [OptiFG] HUDFix=true - "
            f"FSR 3.1 frame generation, 2x, any RTX card")
        return True
    except OSError:
        log("      could not write OptiScaler.ini")
        return False


def set_dx11_bridged_upscaler(exe_dir: Path, log=None) -> None:
    """On D3D11 the model only runs on OptiScaler's D3D12 bridge.

    The author's words: the model flat out refuses to run on DX11, so a
    bridged upscaler has to be selected - and DLSS cannot be that upscaler.
    fsr22_12 is built into OptiScaler itself, so nothing extra is needed.
    """
    log = log or (lambda *_: None)
    p = exe_dir / INI
    try:
        text = p.read_text(encoding="utf8", errors="replace") if p.is_file() else ""
        p.write_text(_ini_set(text, "Upscalers", {"Dx11Upscaler": "fsr22_12"}),
                     encoding="utf8")
        log("      OptiScaler.ini: [Upscalers] Dx11Upscaler=fsr22_12 (the "
            "model does not run on D3D11 itself; FSR 2.2 on D3D12 carries it)")
    except OSError:
        log("      could not write OptiScaler.ini")


# What OptiScaler_dlssnr.ini (the fork's shipped ini, in _research/) says
# about its [Inputs] section - every default is already "auto" = true, but a
# hand-tuned ini or an older one may say otherwise, so they are written out:
#   ; OptiScaler will hook (libxess.dll) and use XeSS Inputs
#   ; true or false - Default (auto) is true
#   EnableXeSSInputs=auto
#   ; OptiScaler will hook Fsr2 Inputs
#   ; true or false - Default (auto) is true
#   EnableFsr2Inputs=auto
#   ; OptiScaler will hook Fsr2 Dx11 Inputs instead of Dx12 one
#   ; true or false - Default (auto) is false
#   UseFsr2Dx11Inputs=auto
#   ; OptiScaler will use Fsr2 Inputs
#   ; true or false - Default (auto) is true
#   UseFsr2Inputs=auto
#   ; OptiScaler will hook Fsr3 Inputs
#   ; true or false - Default (auto) is true
#   EnableFsr3Inputs=auto
#   ; OptiScaler will use Fsr3 Inputs
#   ; true or false - Default (auto) is true
#   UseFsr3Inputs=auto
#   ; OptiScaler will hook FidelityFX (amd_fidelityfx_dx12.dll) API Inputs
#   ; true or false - Default (auto) is true
#   EnableFfxInputs=auto
#   ; OptiScaler will use FidelityFX API Inputs
#   ; true or false - Default (auto) is true
#   UseFfxInputs=auto
# Fsr2Pattern / Fsr3Pattern ("Try to find FSR2 methods with pattern
# matching - Will slow down the loading of the game") stay at their default:
# the export hooks come first, and the overlay can turn pattern search on.
INPUT_KEYS = {
    "fsr": {"EnableFsr2Inputs": "true", "UseFsr2Inputs": "true",
            "EnableFsr3Inputs": "true", "UseFsr3Inputs": "true",
            "EnableFfxInputs": "true", "UseFfxInputs": "true"},
    "xess": {"EnableXeSSInputs": "true"},
}

# And its [Upscalers] section, for the API the game renders with:
#   ; Select Upscaler for Dx12 games
#   ; xess, fsr21, fsr22, ffx (FSR 2.3; 3.1; 4.x), dlss
#   ; Default (auto) is DLSS when capable gpu, FSR4 when capable gpu, XeSS otherwise
#   Dx12Upscaler=auto
# "auto" already lands on DLSS on an RTX card, but the whole point of this
# route is DLSS, so it is pinned. D3D11 is different - see
# set_dx11_bridged_upscaler: the model refuses D3D11, so the bridged FSR
# stays there and DLSS is never the D3D11 upscaler.
DX12_UPSCALER = "dlss"


def enable_inputs(exe_dir: Path, upscaler: str, api: str, log=None) -> None:
    """Make OptiScaler take the game's FSR/XeSS calls as input and run DLSS.

    Only the keys for the upscaler actually seen are touched; the rest of the
    [Inputs] section keeps whatever the file says.
    """
    log = log or (lambda *_: None)
    keys = dict(INPUT_KEYS.get(upscaler, {}))
    if not keys:
        return
    if upscaler == "fsr" and api == "DX11":
        # A D3D11 game calls the D3D11 FSR2 entry points, which OptiScaler
        # hooks "instead of Dx12 one" only when told to.
        keys["UseFsr2Dx11Inputs"] = "true"
    p = exe_dir / INI
    try:
        text = p.read_text(encoding="utf8", errors="replace") if p.is_file() else ""
        text = _ini_set(text, "Inputs", keys)
        if api != "DX11":
            text = _ini_set(text, "Upscalers", {"Dx12Upscaler": DX12_UPSCALER})
        p.write_text(text, encoding="utf8")
        log("      OptiScaler.ini: [Inputs] "
            + ", ".join(f"{k}={v}" for k, v in keys.items())
            + (f"; [Upscalers] Dx12Upscaler={DX12_UPSCALER}" if api != "DX11" else ""))
        log(f"      the game's {'FSR' if upscaler == 'fsr' else 'XeSS'} calls "
            f"go into OptiScaler, which runs DLSS in their place")
    except OSError:
        log("      could not write OptiScaler.ini")


def describe_nr(settings: dict | None) -> list[str]:
    """Human-readable summary of the dials chosen, for the notes."""
    out = []
    if not settings:
        return out
    ws = settings.get("WorkingScale")
    if ws is not None:
        pct = int(round(float(ws) * 100))
        cost = int(round(100 * float(ws) ** 2))
        out.append(f"model resolution {pct}% - about {cost}% of the full-size "
                   f"cost; the frame itself stays full detail")
    pr = settings.get("Preset")
    if pr:
        out.append(f"model preset: {NR_PRESETS.get(int(pr), pr)}")
    try:
        ps = int(float(settings.get("Passes") or 0))
    except (TypeError, ValueError, OverflowError):
        ps = 0
    if ps > 1:
        out.append(f"model passes: {int(ps)}x - each pass runs the whole model "
                   f"again, so about {int(ps)} times its cost")
    st = settings.get("Style")
    if st:
        out.append(f"style: {NR_STYLES.get(int(st), st)}")
    if settings.get("RunBeforeSR"):
        out.append("the neural pass runs before super resolution, at render "
                   "resolution - which is what this build is for. "
                   f"OptiScaler.ini: [{NR_SECTION}] RunBeforeSR=true; turn "
                   "it off there to put the pass back after the upscaler.")
    return out


DRIVER_MIN = "616.56"


def requirements_note(sm: int | None) -> str | None:
    """A warning when this card or driver is outside what the author supports."""
    if sm is None:
        return ("The OptiScaler author states an RTX 50 series card is "
                "required. Your card could not be detected.")
    if sm < 120:
        return ("The OptiScaler author tested RTX 50 only. This tool installs "
                "the community nvngx_dlssnr build compiled for your card, which "
                "is what makes it run here; if the overlay ever says the model "
                "refused, the native route is one click away.")
    from . import gpu
    ok = gpu.driver_at_least(DRIVER_MIN)
    if ok is False:
        return (f"OptiScaler's DLSS-NR needs NVIDIA driver {DRIVER_MIN} or "
                f"newer; you have {gpu.driver_version()}. Update the driver "
                f"first (the 3 September Game Ready driver qualifies).")
    return None
