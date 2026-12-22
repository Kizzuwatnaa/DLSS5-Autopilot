r"""What changed upstream since the last time this was run.

Half of every issue round turns out to be an upstream project that moved -
a release page that changed shape, a new fork someone dropped into their
game folder, a component that stopped publishing the file name we ask for.
Finding that out from bug reports costs a release each time, so this asks
GitHub directly, and remembers what it saw.

    python _tools\upstream_watch.py            # what changed since last run
    python _tools\upstream_watch.py --all      # everything, changed or not
    python _tools\upstream_watch.py --save     # ...and record this as seen

It reports three things:

1. **The components this tool installs** (core/sources.py and friends): the
   newest release of each, and whether the asset names this tool asks for
   are still there. This is the check that would have caught the ffmpeg
   break (#75) and the DLSS5-Reshade-AIO zip (#65) before a user did.
2. **Projects that are watched but not installed** - the ones on the "maybe
   one day" list, so a first release does not go unnoticed.
3. **A search** for repositories that look like they belong in this
   ecosystem and were pushed recently, so a project nobody has mentioned
   yet still shows up.

Nothing here writes to a game folder or downloads a component; it only
reads release pages.
"""
from __future__ import annotations

import json
import subprocess
import sys
import urllib.parse
from datetime import datetime, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

# Release notes are written by other people, and they put emoji in them. A
# Turkish console is cp1254, and printing one killed the whole run half way
# down the list - the same crash the Windows event reader had. Print what
# can be printed and carry on.
for _stream in (sys.stdout, sys.stderr):
    try:
        _stream.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass

from core import amdnr, dxvk, mfg, optiscaler, prefs, refw, sources, video   # noqa: E402

SEEN = prefs.FILE.parent / "upstream-seen.json"

# name -> (releases API, asset names this tool asks for by exact name)
# The asset check is the point: a release that still exists but no longer
# carries the file we ask for is exactly how a download breaks silently.
# "{tag}" in a name is replaced with the release's own tag before checking,
# because half of these are versioned. Ask for what the resolver asks for
# TODAY, not what it used to: a check that cries wolf every run is worse
# than no check.
INSTALLED = {
    "DLSS5-Feeder": (sources.FEEDER_API, ()),
    "dlss5-bridge": (sources.BRIDGE_API, ()),
    "DLSS5-Reshade-AIO": (sources.STANDALONE_API,
                          (sources.STANDALONE_ZIP_NAME,)),
    "OptiScaler (Dagherbou)": (optiscaler.API, ()),
    "OptiScaler fork (y4my4my4m)": (optiscaler.FORK_API, ()),
    "OptiScaler fork (wilsjo2)": (optiscaler.PRESR_API, ()),
    "OptiScaler fork (Janblade)": (optiscaler.JANBLADE_API, ()),
    "OptiScaler fork (jlrouzies)": (optiscaler.JLROUZIES_API, ()),
    "dxvk-remix-plus-dlssnr": (sources.REMIX_RUNTIME_API, sources.REMIX_RUNTIME_ASSETS),
    "ffmpeg (BtbN)": (video.FFMPEG_API, (video.FFMPEG_ASSET,)),
    # The unlock resolves by prefix across its release list and skips a
    # release of another shape, so an exact name here would cry every run
    # since v1.3.2; the tag moving is the signal to look (#141).
    "RTX40MFG-Unlock (dashdogy)": (mfg.API, ()),
    "GITC-Uplift": (sources.UPLIFT_API, ()),
    # the foveated route; pinned to FOVEATED_TAG and the Standalone asset's
    # digest, matched by prefix, so the tag moving is the signal to look
    "CheekyFoveatedDLSS": (sources.FOVEATED_API, ()),
    "Ultimate ASI Loader": (mfg.LOADER_API.split("/releases/")[0] + "/releases/latest",
                             (mfg.LOADER_ASSET,)),
    "REFramework nightly": (refw.API, ("REFramework.zip",)),
    "DXVK": (dxvk.API, ()),
    "neural-upstream": (sources.UPSTREAM_API, (sources.UPSTREAM_ASSET,)),
    # Prereleases only: the release list, not /latest. The asset name
    # carries the version without the tag's "v", so amdnr.asset_bits is the
    # check, not a name here.
    "DLSSNR-AMD": (amdnr.LIST_API, ()),
}

# Watched, deliberately not installed. The note says why, so a future
# session does not have to work it out again.
WATCHED = {
    "chasmlol/reflex2-framewarp-reshade":
        "Reflex 2 Frame Warp as a ReShade add-on (MIT), asked for in #1107. "
        "Not added 2026-12-22 (v0.6.0): Cyberpunk 2077 only, and it needs "
        "nvngx_latewarp.dll taken out of THE FINALS through a Steam sign-in. "
        "Look again if it supports other games.",
    "SmarterGamers/SmarterGamers-DLSS5-Swapper":
        "The maintained fork of DLSS 5 Swapper (MIT): an installer like this "
        "one, _DLSS5_Backup in the game folder. Not a component; its notes "
        "say what else is found in the folders of people who used both.",
    "dashdogy/MFG-Unlocker":
        "RTX40MFG-Unlock renamed. Since v1.5.0 one MFGUnlocker.dll the user "
        "renames to a proxy, and from v1.7.0 a DLSS 5 tab of its own (another "
        "NR hook). mfg.py stays on the v1.2.1 three-file layout until the "
        "owner decides: the new shape is a different route. "
        "CAUTION 2026-12-12 (v1.7.3): hand-uploaded, Defender "
        "Trojan:Win32/Posilod.EB!cl on v1.7.1, embeds modified Intel XeSS "
        "programs against XeSS's no-modification licence. Not added.",
    "3zwr1/AMD-NR---OptiScaler":
        "CAUTION 2026-12-13 (Alpha0.3.5.8.31, linux-alpha4): hand-uploaded, "
        "self-signed, GPL-3.0 with no source published, encrypted launcher "
        "manifest, bundles closed NeuralHub; Mochi DLL comes from OpenNR "
        "(CAUTION), credited MIT. Defender clean. The RDNA2 SM 6.4 Mochi path "
        "excludes APUs (gfx1033 Deck refused in the DLL). Not added.",
    "optiscaler/OptiScaler":
        "CLEAN 2026-12-13 (v0.9.5): GPL-3.0, asset hand-uploaded but CI built "
        "the branch 33 min earlier. Steam Deck route: frame generation (DX12 "
        "games only, FSR3 FG on RDNA2) and FSR 4.1.2 upscale (FSR 3.1 on the "
        "Deck OLED). Not yet a route.",
    "xXJSONDeruloXx/decky-lsfg-vk":
        "CLEAN 2026-12-13 (v0.14.4): BSD-3, hand-uploaded zip, pins "
        "builds.lsfg-vk.dev/lsfg-vk-2.0.0.tar.xz by sha256 08bdbdf3...aa74 "
        "(verified). lsfg-vk itself is CC BY-NC-ND 4.0, off GitHub since "
        "2026-09-05, author asks integrators to contact him: we detect it, "
        "never fetch it. Lossless Scaling (app 993090, branch lsfg-vk) is the user's.",
    "xXJSONDeruloXx/Decky-Framegen":
        "CAUTION 2026-12-13 (v0.17): redistributes AMD driver DLLs "
        "(amdxcffx64/amdxc64) and a prerelease OptiScaler from an unlicensed "
        "hand-uploaded repo. Not added; ~/fgmod detected as a dxgi.dll conflict.",
    "ClarkCheekyKent/CheekyFoveatedDLSS":
        "CLEAN 2026-12-13 (v0.7.0): GPL-3.0, built by GitHub Actions on the "
        "tag commit (SignPath test cert, D:\\a\\ PDB paths), zip re-uploaded "
        "by hand, GitHub sha256 digests match. No NVIDIA DLLs (nvngx_dlssnr "
        "is user-supplied). Defender clean; 0.5.5 (unsigned) was flagged in "
        "its #61. Foveated SR+NR, only on games with DLSS-SR (or OpenXR "
        "stereo). Takes dxgi.dll or version.dll + CheekyFoveatedDLSS\\, "
        "chains another dxgi as dxgi2.dll; HKLM OpenXR layer "
        "XR_APILAYER_CHEEKY_foveated_dlss. Since 3.0 the foveated route "
        "(pinned v0.7.0 Standalone, see INSTALLED); still a conflict beside "
        "any other route.",
    # Upstream settings people asked for (NIS-ISTEKLER #8, #13, #17). No
    # code here until a key ships; then key_check.py and the settings page.
    "clshortfuse/renodx":
        "renodx #650: scene-adaptive NR input exposure (fixed Paper-White "
        "noisy at night, clipped by day). Watch for an auto/adaptive "
        "paper-white key in renodx-dlss5; expose it the release it appears.",
    "Janblade/OptiScaler-F5-DLSSNR-Multipass":
        "#394: Game/Scanned NR input exposure exists on DX12 only; the ask is "
        "native Vulkan (Enshrouded). F5LUT is post-NR, not the same thing. "
        "Expose it on the Vulkan path when a release says so.",
    "wilsjo2/OptiScaler-DLSSNR-PreSR-Multipass":
        "#157: FG resume pause after a menu is fixed at 10 frames "
        "(IFGFeature::UpdateTarget). Watch for an ini key; offer it with FG.",
    "lumenitefx/LumeniteFX":
        "Lumenite #2 (closed, moved to their Discord): a Depth Gate "
        "pre-effect for stale/split emulator depth. Watch for the effect; "
        "until then diagnosis may only name 'stale depth in menus'.",
    # VR. The one route into a headset is ReShade's OpenXR layer, and there
    # is no headset here to prove any of it, so anything that moves in this
    # corner is worth reading before the vr page's wording changes.
    "crosire/reshade":
        "the OpenXR layer the vr page registers ships in ReShade itself "
        "(ReShade64_XR.json). Watch for changes to that manifest's name or "
        "to how the layer is registered - the vr page reads both.",
    "mbucchia/OpenXR-Toolkit":
        "the widest-used OpenXR layer on Windows, with its own upscalers. "
        "People run it beside us: it is a second layer on the same swapchain, "
        "so its notes are where a conflict would show first.",
    "sdli1995/dlssg_for_sm86":
        "frame generation on RTX 30 (sm_86). Releases since 0.4.x, still no "
        "licence, and it "
        "is a version.dll proxy - the same slot as the MFG loader and one of "
        "the OptiScaler proxies. Add only if it publishes releases under a "
        "licence that allows fetching. REJECT 2026-12-12 (0.4.3-bugfix2): "
        "ships NVIDIA's signed DLLs and derived kernels, hand-uploaded by two "
        "accounts, no hash for bugfix2, recurring AV flags. ownfg.py (user "
        "brings the files) is unaffected.",
    "apex-compute/ANR":
        "Apex Neural Rendering (#1023): frame generation for GTX 16, AMD, "
        "Intel and RTX through OptiScaler, not the DLSS 5 neural pass. No "
        "licence on the repository or its files (2026-11-17), so nothing "
        "can be fetched; a licence is what changes the answer.",
    "ShyVortex/dlss-unlocked":
        "MFG 2x-4x on RTX 20/30/40 by bundling DLLs their publishers do not "
        "ship. Bundled binaries - watch for a build that fetches its own.",
    "xenmods/DLSSNR-Cost-Scaler":
        "a nvngx_dlssnr proxy with a resolution dial; a candidate for the "
        "native/renodx routes.",
    "kibblerz/DLSS5-Reshade-AIO":
        "already installed as the standalone route; here too so its shape "
        "changes are noticed.",
    "bmitch87/DLSS5VKLayer":
        "a Vulkan layer, and the name reads like a collision with ReShade's "
        "- but it is Linux only (deb/rpm/tar.gz, no Windows build), so it "
        "cannot share a registry with ours. Nothing to do unless it gains a "
        "Windows layer.",
    "RedDukeDev/dlss5-image-enhancer-zluda":
        "runs the network over a single picture, and on AMD through ZLUDA. "
        "MIT with releases. Not a game route, but it is the third project "
        "getting the network onto Radeon - evidence for the AMD answer in "
        "gpu.AMD_ANSWER, not an install.",
    "banbanzhige/DLSS5Tool":
        "a standalone Windows video and image upscaler (MIT). Writes into "
        "no game folder and hooks nothing, so it is not an OTHER_NGX_HOOKS "
        "entry; overlaps the video player instead.",
    "m0chs/DLSS5-32bit":
        "the same 32-bit approach this tool already ships - ReShade plus a "
        "separate 64-bit helper. Nothing to take from it while it is a beta "
        "with no users; watch in case it lands on marker files that would "
        "share a folder with ours.",
}

# Repositories pushed recently whose name or description looks like this
# ecosystem. Deliberately broad - the point is to be surprised.
SEARCHES = ("dlss5", "dlssnr neural rendering", "dlssg frame generation",
            "nvngx_dlssnr", "reshade dlss addon")


def _iso(s: str) -> str:
    return (s or "")[:16].replace("T", " ")


def _age(s: str) -> str:
    try:
        d = datetime.fromisoformat((s or "").replace("Z", "+00:00"))
        days = (datetime.now(timezone.utc) - d).days
        return "today" if days == 0 else f"{days}d ago"
    except Exception:
        return "?"


def _get(url: str):
    try:
        return sources._json(url)
    except Exception as e:
        return {"__error__": str(e)}


# What a release SAYS it fixed. A component that starts surviving driver
# 616.64, or a fork that fixes a leak, changes the answer this tool gives
# people - and that is never in the version number.
_NOTES: dict[str, str] = {}


def _newest(api: str):
    """(tag, published, assets) of the newest usable release."""
    data = _get(api)
    if isinstance(data, dict) and data.get("__error__"):
        return None, data["__error__"], []
    rels = data if isinstance(data, list) else [data]
    rels = [r for r in rels if isinstance(r, dict) and not r.get("draft")]
    rels.sort(key=lambda r: r.get("published_at") or "", reverse=True)
    if not rels:
        return None, "no releases", []
    r = rels[0]
    _NOTES[api] = "\n".join((r.get("name") or "", r.get("body") or "")).strip()
    return (r.get("tag_name", "?"), r.get("published_at", ""),
            [a.get("name", "") for a in r.get("assets", [])])


def _what_they_fixed(api: str, lines: int = 6) -> list[str]:
    """The first few lines of the release notes, tidied for reading."""
    out = []
    for ln in (_NOTES.get(api) or "").splitlines():
        ln = ln.strip().lstrip("#*-").strip()
        if ln and not ln.startswith(("!", "|", "<", "```")):
            out.append(ln[:110])
        if len(out) >= lines:
            break
    return out


def main() -> int:
    show_all = "--all" in sys.argv
    save = "--save" in sys.argv
    try:
        seen = json.loads(SEEN.read_text(encoding="utf8"))
    except Exception:
        seen = {}
    fresh: dict = {}
    news: list[str] = []

    print("=" * 78)
    print("COMPONENTS THIS TOOL INSTALLS")
    print("=" * 78)
    for name, (api, want) in INSTALLED.items():
        tag, when, assets = _newest(api)
        if tag is None:
            print(f"  !! {name:<30} could not be read: {when}")
            news.append(f"{name}: release page unreadable ({when})")
            continue
        fresh[name] = tag
        moved = seen.get(name) not in (None, tag)
        missing = [w for w in (x.replace("{tag}", tag) for x in want)
                   if w not in assets]
        flag = "NEW " if moved else "    "
        if moved or missing or show_all:
            print(f"  {flag}{name:<30} {tag:<28} {_iso(when)}  ({_age(when)})")
        if moved:
            news.append(f"{name}: {seen.get(name)} -> {tag}")
            # The owner's rule: before a release, read what THEY fixed, not
            # just that a number moved. A component that starts surviving a
            # driver, or fixes a leak, changes what this tool should say.
            for ln in _what_they_fixed(api):
                print(f"         | {ln}")
        if missing:
            print(f"      !! ASKS FOR FILES THAT ARE NOT THERE: {', '.join(missing)}")
            print(f"         release carries: {', '.join(assets[:6]) or '(none)'}")
            news.append(f"{name}: the asset names this tool asks for are gone "
                        f"({', '.join(missing)}) - either a download is broken "
                        f"or it is running on its fallback; check the fallback "
                        f"in sources.resolve_* / video.ensure_ffmpeg still "
                        f"matches what the release carries")

    print()
    print("=" * 78)
    print("WATCHED, NOT INSTALLED")
    print("=" * 78)
    for repo, why in WATCHED.items():
        r = _get(f"https://api.github.com/repos/{repo}")
        if r.get("__error__"):
            print(f"  !! {repo:<40} {r['__error__'][:40]}")
            continue
        tag, when, _ = _newest(f"https://api.github.com/repos/{repo}/releases?per_page=5")
        key = f"watch:{repo}"
        state = f"{tag or 'no release'} | *{r.get('stargazers_count')}"
        fresh[key] = state
        moved = seen.get(key) not in (None, state)
        if moved or show_all:
            print(f"  {'NEW ' if moved else '    '}{repo:<40} {state:<22} "
                  f"pushed {_age(r.get('pushed_at'))}")
            print(f"        {why}")
        if moved:
            news.append(f"{repo}: {seen.get(key)} -> {state}")
            for ln in _what_they_fixed(
                    f"https://api.github.com/repos/{repo}/releases?per_page=5"):
                print(f"         | {ln}")

    print()
    print("=" * 78)
    print("PUSHED IN THE LAST WEEK, LOOKS LIKE THIS ECOSYSTEM")
    print("=" * 78)
    known = {r.lower() for r in WATCHED} | {
        "kizzuwatnaa/dlss5-autopilot", "y4my4my4m/optiscaler_dlssnr_multipass_mfg",
        "wilsjo2/optiscaler-dlssnr-presr-multipass", "dagherbou/optiscaler_dlssnr",
        "janblade/optiscaler-f5-dlssnr-multipass",
        "jlrouzies-fr/optiscaler-dlssnr-presr-multipass"}
    hits: dict[str, dict] = {}
    for q in SEARCHES:
        r = _get("https://api.github.com/search/repositories?sort=updated&order=desc&q="
                 + urllib.parse.quote(f"{q} pushed:>2026-09-01"))
        for x in (r.get("items") or [])[:10]:
            if x["full_name"].lower() not in known:
                hits[x["full_name"]] = x
    for full, x in sorted(hits.items(), key=lambda kv: kv[1].get("pushed_at", ""),
                          reverse=True)[:20]:
        key = f"seen:{full}"
        fresh[key] = "1"
        if key not in seen:
            news.append(f"new repository: {full} (*{x['stargazers_count']})")
        print(f"  {'NEW ' if key not in seen else '    '}{full:<48} "
              f"*{x['stargazers_count']:<5} {_age(x.get('pushed_at'))}")
        if x.get("description"):
            print(f"        {x['description'][:100]}")

    # After the watch: do the keys the installer writes still exist in the
    # builds it installs? Offline, against the download cache, two seconds.
    print()
    print("=" * 78)
    print("KEYS WE WRITE, IN THE CACHED BUILDS (_tools/key_check.py)")
    print("=" * 78)
    try:
        kc = subprocess.run([sys.executable, str(Path(__file__).with_name("key_check.py"))],
                            capture_output=True, text=True, encoding="utf8",
                            errors="replace", timeout=300)
        lines = [ln for ln in kc.stdout.splitlines() if ln.lstrip().startswith("!!")]
        for ln in lines:
            print(ln)
        if kc.returncode:
            news.append(f"key_check: {len(lines)} key(s) the installer writes are not "
                        f"in the cached build that should read them")
        else:
            print("  every key is in its cached build")
    except (OSError, subprocess.SubprocessError) as e:
        print(f"  !! key_check did not run: {e}")

    print()
    print("=" * 78)
    if news:
        print(f"{len(news)} THING(S) CHANGED SINCE THE LAST RUN")
        for n in news:
            print("  -", n)
    else:
        print("nothing changed since the last run")
    print("=" * 78)

    if save:
        try:
            SEEN.parent.mkdir(parents=True, exist_ok=True)
            SEEN.write_text(json.dumps(fresh, indent=1), encoding="utf8")
            print(f"recorded as seen: {SEEN}")
        except OSError as e:
            print(f"could not record: {e}")
    else:
        print("(run again with --save to record this as the new baseline)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
